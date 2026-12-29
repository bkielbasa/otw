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
  build. An update brings the new kernel's symbol file and installs it as
  `KERNEL.SYM`, the old one kept as `PREVIOUS.SYM` with `PREVIOUS.EFI`
  (#486, `docs/updates.md`); the kernel takes whichever of `KERNEL.SYM`,
  `STAGED.SYM` (a kernel on trial) and `PREVIOUS.SYM` is its build's. Each
  release keeps its symbol files as assets (`otw-kernel.sym`,
  `otw-kernel-aarch64.sym`) for `otw-disk crash-stack`.
- **The report file.** At start the kernel makes `EFI\OTW\CRASH.BIN`
  (64 KiB) and notes its disk sectors. When it stops it writes the report
  there with the disk driver alone (no file system, no heap for the
  file, a driver lock taken only if it comes free), then flushes the disk.
  The next start copies the report to `EFI\OTW\CRASH.TXT` and to
  `C:\OTW\CRASH.TXT`, marks it shown, and asks on the desktop whether to
  open it (Notepad). Format: `otw_vm::kernel::crash::saved`.
  A USB boot disk (#1188) is written the same way: its xHCI controller is
  normally driven by its own task, one round at a time with the
  controller's lock held; the stopping CPU takes that lock if it comes
  free (the task between rounds: no transfer of its under way, the
  device waiting for a command) and drives the controller itself, with
  interrupts off: commands of a page at most (the pipes' own buffers, no
  allocation), waits spun, events for other devices dropped, each
  transfer given up after 3 seconds. Not saved when the lock does not
  come free (the controller's task was in the middle of a round: its CPU
  halted, or the stop came in that task) or the disk was unplugged; the
  footer then says why. The footer names the disk the report went to.
  The crash screen comes after the write, so a USB disk that does not
  answer delays it by up to some seconds.
- **Reading it from an image:** `otw-disk cat IMAGE OTW EFI/OTW/CRASH.TXT`.
- **To report it (#485).** The crash screen shows a QR code in its top
  right corner (black on a white square, 3 pixels a module at 1024x768,
  6 at 1920x1080) and, above the footer, the same text as a line to
  type: the report's short form,
  `OTW1|<version>|<arch>|<build>|<frames>|<reason>|<CRC-32>`
  (`otw_vm::kernel::crash::short`): OTW's version, `x64` or `a64`, the
  kernel image's TimeDateStamp, the stack as the kernel image's RVAs
  (hex, `.`-separated, `-` for an address outside it, a final `+` when
  frames were left out), the reason (printable ASCII), and a checksum.
  Nothing in it names the user or the machine. It is at most 180 bytes
  (the outer frames go first, down to eight, then the reason is cut),
  which a version 9 code (53 modules) holds at level M. The QR encoder
  is OTW's own (`otw_vm::kernel::crash::qr`: byte mode, versions 1-40,
  levels L/M/Q/H, the mask by the standard's penalty), tested module
  for module against codes python-qrcode made. CRASH.TXT ends with the
  line too. `otw-disk crash-stack MAP|KERNEL.SYM 'OTW1|...'` turns it
  back into the named stack with the build's linker map (or symbol
  file): it says so when they are another build's.
- **Testing:** a kernel built with `OTW_TEST_PANIC=panic` (or `fault`, a
  CPU exception) stops 8 seconds after its start, unless the start found a
  report (so the start after it shows the report).
- **Damaged memory:** a stop in the heap, or in code that cannot have been
  wrong, is often damage done earlier by something else. A kernel built
  with `OTW_HEAP_CHECK=1` (slower) fills its free memory and looks at it
  when it is given out: `OTW kernel: BUG: [heap]` in the log names a block
  that was written after it was freed, or freed twice. It also logs how much
  of their kernel stacks tasks used, and how many callbacks deep they were.
  Every kernel stops with "ran over the end of its kernel stack" when a task
  did that (#2715). `scripts/kernel-frames.py` says how much each function
  of a built x86_64 kernel takes, and a chain of calls (#2748).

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
`binaries/guests/CRASH.EXE` and `CRASH32.EXE` (`scripts/guests/crash.c`)
crash on purpose.

The dump has SystemInfo, MiscInfo, ThreadList, ModuleList (full paths,
time stamps, checksums, each image's VS_FIXEDFILEINFO from its version
resource and its CodeView record, which debuggers match PDBs by),
MemoryList (every thread's stack, 256 bytes of code round the faulting
instruction, and the blocks the program registered with
`WerRegisterMemoryBlock`) and the Exception stream. rust-minidump's
`minidump-stackwalk` reads CRASH.EXE's and CRASH32.EXE's dumps and walks
the stack from the faulting function out (#487).

Every thread is in the ThreadList with its TEB, its CONTEXT (flags naming
its processor) and its stack from its stack pointer up to the TEB's
StackBase, 64 KiB at most (#508), as Windows' MiniDumpWriteDump and WER
give them, so that `~*k` in WinDbg or minidump-stackwalk shows every
thread. The faulting thread's context is the exception's. The others'
come from the runner (`GuestMemory::thread_registers`): a thread waiting
to run again (the headless runner keeps its CPU state, the bare-metal
kernel its saved registers), a thread under the running one (it let that
one run from inside one of its waits), and, on the bare-metal kernel, a
thread on a CPU of its own that is in a call (its registers at the call,
which it cannot leave without the process's lock the dumping thread
holds). A thread in a call is shown where the call returns (its return
address, the stack pointer past it): its stack walk starts in the
function that made the call, where on Windows it would start in
NTDLL's system call stub. A thread running its own code on a CPU of its
own at that moment is suspended first, as WER does (#642): the dump
asks every other thread to stop (`kernel::suspend`; the runner takes it
back from its code as TerminateThread's does, #582) and reads each where
it stopped, then lets them go on (MiniDumpWriteDump's process goes on; a
crash's ends right after its dump). `GetThreadContext` answers from
the same registers (the caller's own where its call returns; one running
on a CPU of its own is stopped for the read and goes on), writing only
the parts its ContextFlags name, as Windows does
(`scripts/windows-oracle/susp642.c`). `SetThreadContext` changes a
thread stopped in its own code (suspended, or running on a CPU of its
own: stopped for it): CONTEXT_CONTROL, CONTEXT_INTEGER, and for 64-bit
threads CONTEXT_FLOATING_POINT; not the segment or debug registers, nor
a 32-bit thread's x87 and SSE state. A thread stopped in a call (a wait,
or off the CPU taking turns) and the calling thread itself are refused
with ERROR_NOT_SUPPORTED: the registers it goes on from are the call's to
give (.NET then hijacks the thread's return address instead).
`CRASH.EXE threads` (and `CRASH32.EXE threads`)
starts three threads that wait for an event nobody sets, then crashes;
`CRASH.EXE spinner` one that spins in its own code (run with
OTW_PARALLEL_THREADS=1).

WER's settings (#487), from `HKLM` and `HKCU\SOFTWARE\Microsoft\Windows\Windows Error Reporting`:

| Value | Effect |
|---|---|
| `DontShowUI` = 1 | the dump, no dialog |
| `Disabled` = 1 | no dialog; a dump only where a LocalDumps key asks for one |
| `ExcludedApplications\<program.exe>` | no report and no dump (`WerAddExcludedApplication` writes it) |
| `LocalDumps\DumpFolder` | where dumps go (environment variables expanded) |
| `LocalDumps\DumpCount` | how many dumps the folder keeps, the oldest deleted first (10) |
| `LocalDumps\DumpType` | read; every dump is a mini dump |

`LocalDumps\<program.exe>` (under HKLM) overrides LocalDumps for one
program. Unlike Windows, OTW keeps dumps without a LocalDumps key.
A program's `WerSetFlags(WER_FAULT_REPORTING_NO_UI)` takes the dialog
away. `WerReportCreate`/`AddDump`/`Submit` answer as Windows does with
reporting off (S_OK, WerDisabled); nothing is sent.

## Drive C: after an unclean shutdown

When drive C:'s FAT says it was not shut down cleanly, the kernel checks
it at start (as `fsck.fat -n` would, nothing changed) and tells the user
of any problem it found.
