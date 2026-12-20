---
program: crtlocale.c oemfit.py
issues: [942, 963, 951]
prints: "streams: a stream's and a descriptor's text mode (#942): what fputs, fputc, fwrite, fputwc and fputws write ..."
kept_as:
  - crates/otw-win32-core/src/win32/ucrt/testdata/crtlocale-streams-ucrtbase.txt
  - crates/otw-win32-core/src/win32/ucrt/testdata/crtlocale-streams-msvcrt.txt
  - crates/otw-win32-core/src/win32/ucrt/testdata/crtlocale-dbcs-ucrtbase.txt
  - crates/otw-win32-core/src/win32/ucrt/testdata/crtlocale-dbcs-msvcrt.txt
---

# crtlocale-942: `crtlocale.c`, `oemfit.py`

| Program | Prints | Kept as |
| --- | --- | --- |
| `crtlocale.c` run as `crtlocale.exe DLL streams PART` (PART: `basic`, `reads`, `u0` to `u12`, each a process of its own) and `crtlocale.exe DLL dbcs`, DLL `ucrtbase` or `msvcrt` | streams: a stream's and a descriptor's text mode (#942): what fputs, fputc, fwrite, fputwc and fputws write in "w", "wt", "wb" and "a", what fgets, fgetc, fread, fgetwc and ftell read of CR LF, lone CRs and Ctrl+Z, _open, _write and _read in text and binary, _setmode's answers, _set_fmode and _get_fmode, _O_U16TEXT, _O_U8TEXT and _O_WTEXT, and fopen's `ccs=` (the BOM written and read); dbcs: the double-byte locales ".932", ".936", ".949" and ".950" and ".1253"'s bytes that are no character in each conversion (#963), setlocale's names for them, fgetwc and fputwc in them | `crates/otw-win32-core/src/win32/ucrt/testdata/crtlocale-streams-ucrtbase.txt`, `crtlocale-streams-msvcrt.txt` (replayed in `ucrt/textmode_tests.rs`), `crtlocale-dbcs-ucrtbase.txt` and `crtlocale-dbcs-msvcrt.txt` (replayed in `ucrt/locale_tests.rs`) |

Run 50496540369 (2026-12-19, Windows Server 2025 10.0.26100.34034,
image win25-vs2026 20261213.340.1, x64, on branch `ci-942`): #942, #963
and #951, `crtlocale.exe DLL streams PART` and `crtlocale.exe DLL dbcs`
for both DLLs and `oemfit.py`'s M lines; all output kept. What it
settled beyond the kept lines:
- the two DLLs translate alike. MSVCRT reports no invalid parameters,
  its `_get_fmode` gives 0 until `_set_fmode` (the UCRT's `_O_TEXT`), and
  its `_setmode` gives `_O_WTEXT` back for a descriptor in `_O_U8TEXT`;
- `_write` in text mode returns the caller's count, not the bytes with
  CRs; `_read` in text mode returns the bytes it kept and leaves what it
  dropped in the buffer behind them; a stream's buffered text written
  after `_setmode(_O_BINARY)` is still translated at fclose (not
  replayed: OTW's streams have no buffer); Ctrl+Z ends a text stream,
  and ftell after it is the whole file, the buffer's reach (not
  replayed);
- `ccs=UTF-8` writes the BOM EF BB BF, `ccs=UTF-16LE` and `ccs=UNICODE`
  FF FE; reading, a BOM wins over the `ccs=` given; `ccs=ANSI` is no
  mode (fopen NULL, EINVAL); `wb, ccs=UTF-8` is plain "wb";
- in ".932" mbtowc of a byte that is no character writes
  MultiByteToWideChar's private-use unit (0xFF: U+F8F3) before it fails,
  as ".1253" does of 0xAA, 0xD2 and 0xFF (U+F8F9, U+F8FA, U+F8FB); mblen
  gives -1 without EILSEQ for them and for a lead byte cut short;
  wcstombs with room for one byte of a two-byte character writes none of
  it, wcstombs_s with `_TRUNCATE` and room for 2 leaves the lead byte;
  wctomb_s with a size of 0 only counts;
- fgetwc of a lead byte and a line feed is the code page's default
  character (".932": U+30FB, ".936": `?`) and takes the line feed with
  it; a lead byte at the end of the file is WEOF, errno 0;
- conhost keeps the bytes a narrow input read had no room for and gives
  them to the next narrow read or peek first; a wide read, ReadConsoleA,
  ReadFile and FlushConsoleInputBuffer do not see them (the first three
  drop them, the flush leaves them), nor does
  GetNumberOfConsoleInputEvents. ReadConsoleA and ReadFile give a line's
  bytes up to the count asked, cutting a character, the rest at the next
  read.
