---
program: probe999.c
issues: [999, 1011]
prints: "probe999.exe crt DLL (ucrtbase or msvcrt, looked up with GetProcAddress): a stream's buffer (#999): files of ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/probe999-outline-windows.txt
  - crates/otw-win32-core/src/win32/ucrt/testdata/probe999-crt-ucrtbase.txt
  - crates/otw-win32-core/src/win32/ucrt/testdata/probe999-crt-msvcrt.txt
---

# probe999: `probe999.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `probe999.c` | `probe999.exe crt DLL` (ucrtbase or msvcrt, looked up with GetProcAddress): a stream's buffer (#999): files of 10000 bytes with a Ctrl+Z at 100, 4095, 4096, 5000 or 9000 read with fgetc in r, rb and r+, ftell and the descriptor's position at five places, at the end and after fseek(0, SEEK_CUR); fread of 5000 and 3000; what reaches the disk as fputc fills a stream, with setvbuf's sizes and modes, setbuf, fseek, _flushall and fflush(NULL); a child process's buffered stream and stdout after exit, _exit, ExitProcess, TerminateProcess, FreeLibrary, ExitThread and a return from main. `probe999.exe outline` (#1011): the move/size loop with SPI_GETDRAGFULLWINDOWS 0, the screen's pixels at each WM_MOVING and WM_SIZING. What it showed (both run-times the same, but for the UCRT's invalid-parameter handler): a stream on a file buffers 4096 bytes as the program gave them and writes them, translated by the descriptor's mode then, when it is full and another byte comes, at fflush, fclose, fseek, setvbuf, _flushall and fflush(NULL), and at exit, _exit and ExitProcess (not TerminateProcess); setvbuf's size is rounded down to an even one, under 2 is EINVAL; a fill reads 4096 raw bytes (512 first after fseek of a stream for reading alone); a Ctrl+Z ends a fill's text and the descriptor's reads until it is positioned, which ftell does, so the next fill goes on past it; ftell works the fill's raw size out from the file's end, else takes it to be the buffer's (512 for a fill of 512 or less), wrong after a Ctrl+Z as Windows is. The outline is the window's edge as shown, four wide, every pixel XORed with white, drawn first after the step whose rectangle differs from the window's, moved at each change and gone before WM_CAPTURECHANGED | `crates/otw-win32-core/src/win32/testdata/probe999-outline-windows.txt` (the `outline` output through the filter its header describes), replayed by `user::movesize_tests::the_outline_moves_with_each_step_as_on_windows`; `crates/otw-win32-core/src/win32/ucrt/testdata/probe999-crt-ucrtbase.txt` and `probe999-crt-msvcrt.txt`, replayed by `ucrt::streambuf_tests` |
