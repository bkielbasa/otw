# Crash reports

What OTW keeps when something fails (#28).

## The kernel stops

The crash screen (white on blue) shows the reason (the panic's message
and place, or the CPU exception with its address), the CPU, the kernel's
version and how long it ran, the registers of a CPU exception, the stack
named from the kernel's symbols, and the last lines of the kernel's log.
The other CPUs halt at their next interrupt.

- **Stack.** x86_64: the kernel is built with Windows x64 unwind data
  (`-C force-unwind-tables=yes` in `baremetal/.cargo/config.toml`: the
  UEFI target emits no `.pdata` by default), walked as RtlVirtualUnwind
  does (`otw_vm::kernel::crash::unwind`). LLVM points RBP into the middle
  of a Win64 frame, so following RBP would not work. ARM64: the frame
  records (X29), kept with `-C force-frame-pointers=yes`.
- **Symbols.** The linker writes a map (`/MAP`); `build-os-image.sh` turns
  it into `EFI\OTW\KERNEL.SYM` (`otw-disk symbols MAP OUT`, v0 names
  demangled). The kernel reads it at start and uses it only if its
  timestamp is the image's own (the PE header's TimeDateStamp). Without it,
  frames are `otw-kernel.efi+0xRVA`: symbolize them with the map of the same
  build.
- **The report file.** At start the kernel makes `EFI\OTW\CRASH.BIN`
  (64 KiB) and notes its disk sectors. When it stops it writes the report
  there with the disk driver alone (no file system, no heap for the
  file, a driver lock taken only if it comes free), then flushes the disk.
  The next start copies the report to `EFI\OTW\CRASH.TXT` and to
  `C:\OTW\CRASH.TXT`, marks it shown, and asks on the desktop whether to
  open it (Notepad). Format: `otw_vm::kernel::crash::saved`.
- **Reading it from an image:** `otw-disk cat IMAGE OTW EFI/OTW/CRASH.TXT`.
- **Testing:** a kernel built with `OTW_TEST_PANIC=panic` (or `fault`, a
  CPU exception) stops 8 seconds after its start, unless the start found a
  report (so the start after it shows the report).

## A program crashes

An exception nobody handles (no frame handler, no vectored handler, and
no top-level filter that took it) ends the process as on Windows, and
OTW reports it as Windows Error Reporting does
(`otw_vm::win32::werfault`): the desktop shows "*program* has stopped
working" with the exception code, the fault address and its module, and
one answer, *Close program*; a minidump (`MiniDumpWriteDump`'s format,
with the faulting thread's context and stack) goes to
`%LOCALAPPDATA%\CrashDumps\<program>.<pid>.dmp`. No report when the
program set SEM_NOGPFAULTERRORBOX (SetErrorMode) or its top-level filter
answered EXCEPTION_EXECUTE_HANDLER (it reported the crash itself).
`OTW_CRASH_REPORTS=0` turns reports off, `OTW_CRASH_DUMPS=0` the dumps.
`binaries/guests/CRASH.EXE` (`scripts/guests/crash.c`) crashes on purpose.

## Drive C: after an unclean shutdown

When drive C:'s FAT says it was not shut down cleanly, the kernel checks
it at start (as `fsck.fat -n` would, nothing changed) and tells the user
of any problem it found.
