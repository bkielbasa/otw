//! Another process's threads (#1108): SuspendThread, ResumeThread,
//! GetThreadContext and SetThreadContext on a thread of a process other
//! than the caller's (an OpenThread handle, the hThread CreateProcess
//! gave), and NtSuspendProcess and NtResumeProcess. What launchers,
//! debuggers, crash reporters (crashpad, WER) and sandbox brokers do: a
//! child created suspended has its initial context read (its entry point
//! in Rcx or Eax, its PEB in Rdx or Ebx), maybe changed, and is resumed;
//! a running process's threads are suspended and read.
//!
//! Windows (scripts/windows-oracle/ctx1108.c, notes/ctx1108.md):
//!
//! - a child's first thread before it first runs has a suspend count of
//!   1 (SuspendThread says 1, ResumeThread then 2, then 1, and it runs);
//!   its context is RtlUserThreadStart's start: the PC there, Rcx the
//!   image's entry point and Rdx the PEB (x86: Eax and Ebx; WOW64 alike),
//!   the stack pointer in its stack (Rsp 8 past a 16-byte boundary), the
//!   other integer registers 0, EFlags 0x200 (x86 0x202), MXCSR 0x1F80;
//! - SetThreadContext of it before the first resume changes where it
//!   starts: a new Rcx/Eax runs as the entry point, a new PC runs there;
//! - a thread suspended in its own code stops there and its context is
//!   read; one running is read too (stopped for the read);
//! - NtSuspendProcess raises every thread's suspend count by one,
//!   NtResumeProcess lowers each (a thread SuspendThread suspended too);
//! - each call needs its right: THREAD_GET_CONTEXT, THREAD_SET_CONTEXT,
//!   THREAD_SUSPEND_RESUME (`access::CALLS`);
//! - Wow64GetThreadContext and Wow64SetThreadContext of a 64-bit
//!   process's thread fail with ERROR_INVALID_PARAMETER; Wow64SuspendThread
//!   is SuspendThread.
//!
//! Each process's registers belong to the runner that runs it, so the
//! caller asks: it raises the thread's suspend count (system-wide,
//! `kernel::suspend`) for as long as it reads, has the owner's CPUs
//! stopped (`threads::ask_to_stop`), and asks the owner (`remote::Request::
//! Context`, `SetContext`), which answers from the registers the thread
//! stopped with (its runner's hold serves the request), or from its own
//! records of a thread off the CPU. The first thread of a process waiting
//! to be resumed has its initial context in that process
//! (`SyncState::first_start`), changed there, and read by the runner as
//! it starts it (`SystemCalls::first_entry`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::FullRegisters;
use crate::win32::remote::{self, Reply, Request};
use crate::win32::{ApiContext, GuestMemory};

/// The first thread's initial context while its process waits to be
/// resumed: as reported, and as SetThreadContext has made it since.
#[derive(Clone, Debug, Default)]
pub struct FirstStart {
    pub thread: u32,
    pub reported: FullRegisters,
    pub current: FullRegisters,
}

/// EFlags of a thread's initial context: x64's 0x200, x86's 0x202.
const EFLAGS_X64: u64 = 0x200;
const EFLAGS_X86: u64 = 0x202;
/// MXCSR's start: every exception masked.
const MXCSR: u32 = 0x1F80;

/// The first thread's initial context, as Windows gives it for a child
/// created suspended (`ctx1108.c`, "initial:"): the PC where the thread
/// starts (BaseThreadInitThunk's code, OTW's first thread's start, or
/// else what GetProcAddress gives for Windows' RtlUserThreadStart), the image's entry point in Rcx (x86 Eax,
/// ARM64 X0), the PEB in Rdx (x86 Ebx, ARM64 X1), the stack pointer in
/// its stack 8 past a 16-byte boundary (x86 4), the rest 0.
pub fn initial_registers(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> FullRegisters {
    let wide = memory.ptr_size() == 8;
    let teb = memory.current_tib();
    let read = |memory: &mut dyn GuestMemory, at: u32| if wide { memory.read_u64(at) } else { memory.read_u32(at).map(u64::from) }.unwrap_or(0);
    let peb = read(memory, teb + if wide { 0x60 } else { 0x30 });
    let base = ctx.image_base;
    let entry = memory.read_u32(base + 0x3C).and_then(|nt| memory.read_u32(base + nt + 0x28)).filter(|&rva| rva != 0).map_or(0, |rva| u64::from(base) + u64::from(rva));
    first_registers(ctx, memory, teb, entry, peb)
}

/// The initial context of the thread whose TEB is `teb` (0 when it has
/// none yet: no stack pointer), to run `entry(parameter)`.
pub(super) fn first_registers(ctx: &ApiContext, memory: &mut dyn GuestMemory, teb: u32, entry: u64, parameter: u64) -> FullRegisters {
    let (wide, arm64) = (memory.ptr_size() == 8, memory.is_arm64());
    let stack_base = match (teb, wide) {
        (0, _) => 0,
        (_, true) => memory.read_u64(teb + 8).unwrap_or(0),
        _ => memory.read_u32(teb + 4).map_or(0, u64::from),
    };
    // (Without that code, where GetProcAddress finds RtlUserThreadStart.)
    let start = crate::win32::native::thread_start(ctx, memory)
        .or_else(|| crate::win32::kernel32::dynamic_thunk(ctx, "ntdll.dll", "RtlUserThreadStart"))
        .map_or(entry, u64::from);
    let mut full = FullRegisters { mxcsr: MXCSR, ..FullRegisters::default() };
    if arm64 {
        full.arm64_pc = start;
        full.arm64_x[0] = entry;
        full.arm64_x[1] = parameter;
        full.arm64_sp = stack_base.saturating_sub(0x40) & !0xF;
    } else if wide {
        full.rip = start;
        full.gpr[1] = entry;
        full.gpr[2] = parameter;
        full.gpr[4] = (stack_base.saturating_sub(0x30) & !0xF) + 8;
        full.eflags = EFLAGS_X64;
    } else {
        full.rip = start;
        full.gpr[0] = entry;
        full.gpr[3] = parameter;
        full.gpr[4] = (stack_base.saturating_sub(0x150) & !0xF) + 4;
        full.eflags = EFLAGS_X86;
    }
    full
}

/// The process is about to wait to be resumed (`ApiContext::starting`):
/// its first thread's initial context is kept for others to read and
/// change until it runs.
pub fn note_first_start(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let thread = memory.current_thread();
    let registers = initial_registers(ctx, memory);
    ctx.shared.borrow_mut().sync.first_start = Some(FirstStart { thread, reported: registers.clone(), current: registers });
}

/// Where the first thread's code starts (`SystemCalls::first_entry`):
/// `entry`, the image's entry point, unless SetThreadContext changed its
/// initial context meanwhile. A new PC: there (called as the entry point
/// is, given the PEB); else a new Rcx (x86 Eax, ARM64 X0): that, as the
/// entry point, as on Windows.
pub fn first_entry(ctx: &ApiContext, entry: u64) -> u64 {
    let Some(start) = ctx.shared.borrow_mut().sync.first_start.take() else { return entry };
    let (was, now) = (&start.reported, &start.current);
    let arm64 = ctx.shared.borrow().arm64;
    let x64 = ctx.shared.borrow().x64;
    if arm64 {
        if now.arm64_pc != was.arm64_pc {
            return now.arm64_pc;
        }
        if now.arm64_x[0] != was.arm64_x[0] {
            return now.arm64_x[0];
        }
        return entry;
    }
    if now.rip != was.rip {
        return now.rip;
    }
    let slot = if x64 { 1 } else { 0 };
    if now.gpr[slot] != was.gpr[slot] {
        return now.gpr[slot];
    }
    entry
}

/// Whether thread `id` is the first thread of process `pid` waiting to
/// be resumed, not yet run: its suspend count is that wait's 1 and
/// `kernel::suspend`'s count of it.
pub fn first_unstarted(pid: u32, id: u32) -> bool {
    crate::win32::spawn::suspended(pid) && crate::win32::tid::first_thread(pid) == id
}

/// Thread `id`'s registers, here in its own process, for another
/// (`Request::Context`): the initial context of the first thread not yet
/// run; those a suspended thread stopped with; or as GetThreadContext
/// reads a thread of the process (off the CPU, in a call).
pub fn registers_here(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) -> Option<FullRegisters> {
    if let Some(start) = ctx.shared.borrow().sync.first_start.as_ref().filter(|s| s.thread == id) {
        return Some(start.current.clone());
    }
    if let Some(parked) = crate::kernel::suspend::parked(id) {
        return Some(parked.registers);
    }
    if id == memory.current_thread() {
        return None;
    }
    super::stopped_registers(ctx, memory, id)
}

/// SetThreadContext of thread `id` here, for another process
/// (`Request::SetContext`): `change` makes its registers from those it
/// has. The first thread not yet run starts from them; a thread stopped
/// in its own code goes on from them; one stopped in a wait finishes it
/// first (#1570), as in its own process.
pub fn set_registers_here(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, change: impl FnOnce(&mut FullRegisters)) -> bool {
    if let Some(start) = ctx.shared.borrow_mut().sync.first_start.as_mut().filter(|s| s.thread == id) {
        change(&mut start.current);
        return true;
    }
    if let Some(parked) = crate::kernel::suspend::parked(id) {
        let mut registers = parked.registers;
        change(&mut registers);
        return crate::kernel::suspend::set_parked(id, registers);
    }
    if id == memory.current_thread() {
        return false;
    }
    super::set_stopped_registers(ctx, memory, id, change)
}

/// Ask process `pid` `request` about its thread `id`, the thread
/// suspended meanwhile (and asked to stop) unless it is already, or is
/// the first thread not yet run. Err(the Win32 error): it cannot be
/// suspended (ERROR_NOT_SUPPORTED), the process said no, or it does not
/// answer (ERROR_NOT_SUPPORTED).
fn ask_suspended(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, id: u32, request: Request) -> Result<Reply, u32> {
    const ERROR_NOT_SUPPORTED: u32 = 50;
    let unstarted = first_unstarted(pid, id);
    let temporary = !unstarted && !crate::kernel::suspend::asked(id);
    if temporary && crate::kernel::suspend::suspend(id).is_none() {
        return Err(ERROR_NOT_SUPPORTED);
    }
    if !unstarted {
        super::ask_to_stop(ctx, memory, id);
    }
    let reply = remote::ask(ctx, memory, pid, request);
    if temporary {
        super::let_go(ctx, id);
    }
    match reply {
        Some(Reply::Failed(error)) => Err(error),
        Some(reply) => Ok(reply),
        None => Err(ERROR_NOT_SUPPORTED),
    }
}

/// GetThreadContext of thread `id` of process `pid`, not the caller's:
/// its registers once it has stopped (a running one is stopped for the
/// read and goes on, as on Windows). `wow64`: Wow64GetThreadContext.
pub fn other_registers(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, id: u32, wow64: bool) -> Result<FullRegisters, u32> {
    match ask_suspended(ctx, memory, pid, id, Request::Context { id, wow64 })? {
        Reply::Registers(full) => Ok(*full),
        _ => Err(50),
    }
}

/// SetThreadContext of thread `id` of process `pid`, not the caller's:
/// the byte ranges `parts` of the CONTEXT `context` (laid out as `x64`
/// and `arm64` say) put in its registers. `wow64`:
/// Wow64SetThreadContext.
#[allow(clippy::too_many_arguments)]
pub fn set_other_registers(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, id: u32, context: Vec<u8>, parts: Vec<(usize, usize)>, x64: bool, arm64: bool, wow64: bool) -> Result<(), u32> {
    let request = Request::SetContext { id, context, parts, x64, arm64, wow64 };
    ask_suspended(ctx, memory, pid, id, request).map(|_| ())
}

/// SuspendThread (`suspend`) or ResumeThread of the first thread of
/// process `pid`, `id`, which has not run yet: its count before, the
/// wait to be resumed counting 1 (`ctx1108.c`: "created suspended:
/// suspend -> 1", "resume -> 2", then 1 and it runs). None: refused (at
/// MAXIMUM_SUSPEND_COUNT).
pub fn suspend_unstarted(pid: u32, id: u32, suspend: bool) -> Option<u32> {
    if suspend {
        return crate::kernel::suspend::suspend(id).map(|before| before + 1);
    }
    if crate::kernel::suspend::count(id) > 0 {
        return Some(crate::kernel::suspend::resume(id) + 1);
    }
    crate::win32::kobj::with(|k| {
        if let Some(process) = k.processes.get_mut(&pid) {
            process.suspended = false;
        }
    });
    crate::win32::kobj::notify();
    Some(1)
}

/// NtSuspendProcess (`suspend`) or NtResumeProcess of process `pid`, not
/// the caller's: every thread of it is suspended or resumed once, as
/// SuspendThread and ResumeThread do each (`ctx1108.c`: afterwards
/// SuspendThread says 1; NtResumeProcess lowers a count SuspendThread
/// raised; one not suspended stays so).
pub fn suspend_process(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, suspend: bool) {
    for id in crate::win32::tid::threads_of(pid) {
        if first_unstarted(pid, id) {
            suspend_unstarted(pid, id, suspend);
        } else if suspend {
            if crate::kernel::suspend::suspend(id).is_some() {
                super::ask_to_stop(ctx, memory, id);
            }
        } else if crate::kernel::suspend::resume(id) == 1 {
            super::wake_thread(ctx, id);
        }
    }
}

/// PROCESS_SUSPEND_RESUME.
const PROCESS_SUSPEND_RESUME: u32 = 0x800;
const STATUS_SUCCESS: u32 = 0;
const STATUS_NOT_IMPLEMENTED: u32 = 0xC000_0002;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;

/// NtSuspendProcess (`suspend`) or NtResumeProcess of the process
/// `handle` names: another process's (its handle with
/// PROCESS_SUSPEND_RESUME, as the call documents), whose threads are each
/// suspended or resumed once ([`suspend_process`]). The calling process
/// itself is not suspended so (STATUS_NOT_IMPLEMENTED).
pub fn nt_suspend_process(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, suspend: bool) -> u32 {
    let object = ctx.shared.borrow().sync.objects.get(&handle).cloned();
    let pid = match object {
        Some(super::Object::Process { pid, thread: None, .. }) => pid,
        _ if handle == u32::MAX => return STATUS_NOT_IMPLEMENTED,
        Some(_) => return STATUS_OBJECT_TYPE_MISMATCH,
        None => return STATUS_INVALID_HANDLE,
    };
    if pid == ctx.shared.borrow().pid {
        return STATUS_NOT_IMPLEMENTED;
    }
    if super::access::denies(ctx, handle, PROCESS_SUSPEND_RESUME) {
        return STATUS_ACCESS_DENIED;
    }
    suspend_process(ctx, memory, pid, suspend);
    STATUS_SUCCESS
}
