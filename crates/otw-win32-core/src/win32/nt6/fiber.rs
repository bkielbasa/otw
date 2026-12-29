//! KERNEL32's fibers (#2152): ConvertThreadToFiber(Ex),
//! ConvertFiberToThread, CreateFiber(Ex), SwitchToFiber, DeleteFiber and
//! IsThreadAFiber, in 32-bit, x64 and ARM64 processes, as measured on
//! Windows (`scripts/windows-oracle/fib2152.c`, run 51783810050, Server
//! 2025 and 2022, both bitnesses; `testdata/fib2152-windows.txt`):
//!
//! - a fiber is a block whose first field is its FiberData (what
//!   GetFiberData reads: `*(PVOID *)GetCurrentFiber()`); the TEB's
//!   NT_TIB.FiberData holds the running fiber (GetCurrentFiber, an
//!   intrinsic reading gs:[0x20] or fs:[0x10]: 0x1E00 before a thread is
//!   one, 0 after ConvertFiberToThread), SameTebFlags' HasFiberData bit
//!   (0x4) says the thread is one (IsThreadAFiber);
//! - SwitchToFiber keeps the running fiber's registers and the TEB's
//!   stack fields (ExceptionList, StackBase, StackLimit,
//!   DeallocationStack, GuaranteedStackBytes) in its block and takes the
//!   other's; each fiber has fiber-local storage of its own (a new one's
//!   slots are 0; ConvertFiberToThread keeps the thread's values), and
//!   DeleteFiber calls the FlsAlloc callbacks of the fiber's values;
//! - an x64 or ARM64 fiber's MXCSR is its own (a new one starts at
//!   0x1F80, whatever the flags); on x86 a fiber made or converted with
//!   FIBER_FLAG_FLOAT_SWITCH keeps its own x87 control and status words
//!   and MXCSR (a new one starts with 0x027F, 0 and 0x1F80) and finds the
//!   x87 stack empty and the XMM registers as the fiber before left them;
//!   one without the flag finds the whole floating-point state as it was
//!   left (`rev2806.c fpu`, run 52565147415, #2184);
//! - a new fiber's stack: committed as asked (rounded to pages; what the
//!   program's header commits for 0), reserved as asked (rounded to 64
//!   KiB; what the header reserves for 0, #2587), and when the commit is
//!   not less than the reserve, the commit rounded up to 1 MiB. OTW maps
//!   it whole; StackLimit is where Windows commits to;
//! - its routine starts with its parameter and a return address at
//!   `[rsp]` (rsp % 16 == 8); when it returns, the thread ends with code 0
//!   (whatever the routine left in RAX); DeleteFiber of the running fiber
//!   ends the thread with 1;
//! - flags other than FIBER_FLAG_FLOAT_SWITCH: ERROR_INVALID_PARAMETER;
//!   ConvertThreadToFiber of a fiber: ERROR_ALREADY_FIBER; CreateFiber
//!   from a thread that is no fiber, or with a NULL routine, succeeds.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, HashMap};

use super::{fail, set_error};
use crate::kernel::memory::{FullRegisters, Resume};
use crate::kernel::stack::Header;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_ALREADY_FIBER: u32 = 1280;
const ERROR_ALREADY_THREAD: u32 = 1281;

const FIBER_FLAG_FLOAT_SWITCH: u32 = 1;
/// SameTebFlags' HasFiberData.
const HAS_FIBER_DATA: u16 = 0x4;

const PAGE: u64 = 0x1000;

/// Where a fiber's routine returns to: the thread ends (code 0).
pub const RETURNED: &str = "OTW_FiberReturned";

/// The fibers of a process, by their blocks' addresses.
#[derive(Debug, Default)]
pub struct Fibers {
    fibers: HashMap<u64, Fiber>,
    /// FlsAlloc's indices that are in use, with their callbacks (0: none).
    fls: BTreeMap<u32, u64>,
}

#[derive(Clone, Debug, Default)]
struct Fiber {
    /// Where it goes on when switched to; None while it runs.
    context: Option<Context>,
    /// What a 32-bit fiber of `FIBER_FLAG_FLOAT_SWITCH` keeps of the
    /// floating-point state while it does not run (None: no such fiber).
    float: Option<FloatWords>,
    /// The stack CreateFiber made for it: base and size.
    stack: Option<(u64, u64)>,
    /// Its fiber-local values while it does not run (0s left out).
    fls: BTreeMap<u32, u64>,
}

/// The x87 control and status words and MXCSR: all Windows keeps of the
/// floating-point state for a fiber (#2184).
#[derive(Clone, Copy, Debug)]
struct FloatWords {
    control: u16,
    status: u16,
    mxcsr: u32,
}

impl FloatWords {
    /// A new fiber's.
    const NEW: Self = Self { control: super::ctx_state::FRESH_FCW, status: 0, mxcsr: 0x1F80 };

    fn of(memory: &mut dyn GuestMemory) -> Self {
        let Some(full) = memory.full_registers() else { return Self::NEW };
        let image = full.x87_image();
        Self { control: u16::from_le_bytes([image[0], image[1]]), status: u16::from_le_bytes([image[2], image[3]]), mxcsr: full.mxcsr }
    }

    /// The registers a 32-bit thread goes on with at `resume` with these
    /// words: the x87 stack empty, all else as the processor has it.
    fn resumed(self, memory: &mut dyn GuestMemory, resume: Resume) -> FullRegisters {
        let mut full = memory.full_registers().unwrap_or_else(|| FullRegisters { eflags: 0x202, ..Default::default() });
        let [eax, ebx, ecx, edx, esi, edi] = resume.regs.unwrap_or_default();
        for (slot, value) in [eax, ecx, edx, ebx, resume.esp, resume.ebp, esi, edi].into_iter().enumerate() {
            full.gpr[slot] = value.into();
        }
        full.rip = resume.eip.into();
        full.mxcsr = self.mxcsr;
        let mut image = full.x87_image();
        image[0..2].copy_from_slice(&self.control.to_le_bytes());
        image[2..4].copy_from_slice(&self.status.to_le_bytes());
        image[4] = 0;
        // (An all-zero image would be none given: its unused MXCSR_MASK
        // says it is one.)
        image[28] = 0xFF;
        full.set_x87_image(&image);
        full
    }
}

#[derive(Clone, Debug)]
enum Context {
    Full(FullRegisters),
    X86(Resume),
}

/// Where a TEB keeps what fibers switch, for a 64-bit and a 32-bit
/// thread.
struct Teb {
    exception_list: u64,
    stack_base: u64,
    stack_limit: u64,
    fiber_data: u64,
    deallocation: u64,
    guarantee: u64,
    same_teb_flags: u64,
}

fn teb_fields(wide: bool) -> Teb {
    if wide {
        Teb { exception_list: 0, stack_base: 0x08, stack_limit: 0x10, fiber_data: 0x20, deallocation: 0x1478, guarantee: 0x1748, same_teb_flags: 0x17EE }
    } else {
        Teb { exception_list: 0, stack_base: 0x04, stack_limit: 0x08, fiber_data: 0x10, deallocation: 0xE0C, guarantee: 0xF78, same_teb_flags: 0xFCA }
    }
}

/// A fiber's block: FiberData, ExceptionList, StackBase, StackLimit,
/// DeallocationStack (pointers), GuaranteedStackBytes.
fn block_size(width: u64) -> u32 {
    (5 * width + 8) as u32
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "ConvertFiberToThread" | "IsThreadAFiber" | RETURNED => 0,
        "ConvertThreadToFiber" | "SwitchToFiber" | "DeleteFiber" => 1,
        "ConvertThreadToFiberEx" => 2,
        "CreateFiber" => 3,
        "CreateFiberEx" => 5,
        _ => return None,
    })
}

/// The calls that end the thread: a fiber's routine returned, or
/// DeleteFiber of the running fiber.
pub fn exits(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let code = match name {
        RETURNED => 0,
        "DeleteFiber" if a.first().is_some_and(|&fiber| fiber != 0 && fiber == current(memory)) => 1,
        _ => return None,
    };
    let outcome = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("ExitThread".into()), &[code], 0)?;
    Some(ApiOutcome { arg_count: arg_count(name).unwrap_or(0), ..outcome })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        "IsThreadAFiber" => u64::from(is_fiber(memory)),
        "ConvertThreadToFiber" => convert(ctx, memory, arg(0), 0),
        "ConvertThreadToFiberEx" => convert(ctx, memory, arg(0), arg(1) as u32),
        "ConvertFiberToThread" => convert_back(ctx, memory),
        "CreateFiber" => create(ctx, memory, arg(0), 0, 0, arg(1), arg(2)),
        "CreateFiberEx" => create(ctx, memory, arg(0), arg(1), arg(2) as u32, arg(3), arg(4)),
        "SwitchToFiber" => {
            switch(ctx, memory, arg(0));
            0
        }
        "DeleteFiber" => {
            delete(ctx, memory, arg(0));
            0
        }
        _ => return None,
    })
}

fn wide(memory: &dyn GuestMemory) -> bool {
    memory.ptr_size() == 8
}

fn teb(memory: &dyn GuestMemory) -> u64 {
    u64::from(memory.current_tib())
}

fn rd(memory: &mut dyn GuestMemory, va: u64) -> u64 {
    if wide(memory) { memory.read_u64_at(va).unwrap_or(0) } else { u64::from(memory.read_u32_at(va).unwrap_or(0)) }
}

fn wr(memory: &mut dyn GuestMemory, va: u64, value: u64) {
    if wide(memory) {
        let _ = memory.write_u64_at(va, value);
    } else {
        let _ = memory.write_u32_at(va, value as u32);
    }
}

fn same_teb_flags(memory: &mut dyn GuestMemory) -> (u64, u16) {
    let at = teb(memory) + teb_fields(wide(memory)).same_teb_flags;
    let bytes = memory.read_bytes_at(at, 2).unwrap_or_default();
    (at, bytes.get(..2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])))
}

fn is_fiber(memory: &mut dyn GuestMemory) -> bool {
    same_teb_flags(memory).1 & HAS_FIBER_DATA != 0
}

fn set_fiber(memory: &mut dyn GuestMemory, on: bool) {
    let (at, flags) = same_teb_flags(memory);
    let flags = if on { flags | HAS_FIBER_DATA } else { flags & !HAS_FIBER_DATA };
    let _ = memory.write_bytes_at(at, &flags.to_le_bytes());
}

/// The running fiber: the TEB's FiberData.
fn current(memory: &mut dyn GuestMemory) -> u64 {
    let at = teb(memory) + teb_fields(wide(memory)).fiber_data;
    rd(memory, at)
}

/// The TEB's stack fields into a fiber's block, or (`to_teb`) back.
fn move_stack_fields(memory: &mut dyn GuestMemory, fiber: u64, to_teb: bool) {
    let width = u64::from(memory.ptr_size());
    let t = teb_fields(width == 8);
    let teb = teb(memory);
    for (index, field) in [t.exception_list, t.stack_base, t.stack_limit, t.deallocation].into_iter().enumerate() {
        let in_block = fiber + (index as u64 + 1) * width;
        let (from, to) = if to_teb { (in_block, teb + field) } else { (teb + field, in_block) };
        let value = rd(memory, from);
        wr(memory, to, value);
    }
    let in_block = fiber + 5 * width;
    let (from, to) = if to_teb { (in_block, teb + t.guarantee) } else { (teb + t.guarantee, in_block) };
    let value = memory.read_u32_at(from).unwrap_or(0);
    let _ = memory.write_u32_at(to, value);
}

fn new_block(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u64> {
    let size = block_size(u64::from(memory.ptr_size()));
    let at = ctx.shared.borrow_mut().heap.alloc(size)?;
    let _ = memory.fill_bytes(at, 0, size as usize);
    Some(u64::from(at))
}

fn convert(ctx: &ApiContext, memory: &mut dyn GuestMemory, parameter: u64, flags: u32) -> u64 {
    if flags & !FIBER_FLAG_FLOAT_SWITCH != 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    if is_fiber(memory) {
        return fail(ctx, ERROR_ALREADY_FIBER);
    }
    let Some(fiber) = new_block(ctx, memory) else { return fail(ctx, ERROR_NOT_ENOUGH_MEMORY) };
    wr(memory, fiber, parameter);
    move_stack_fields(memory, fiber, false);
    let at = teb(memory) + teb_fields(wide(memory)).fiber_data;
    wr(memory, at, fiber);
    set_fiber(memory, true);
    let float = (!wide(memory) && flags & FIBER_FLAG_FLOAT_SWITCH != 0).then_some(FloatWords::NEW);
    ctx.shared.borrow_mut().nt6.fibers.fibers.insert(fiber, Fiber { float, ..Fiber::default() });
    trace(|| format!("ConvertThreadToFiber({parameter:#x}) = {fiber:#x}"));
    set_error(ctx, 0);
    fiber
}

fn convert_back(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    if !is_fiber(memory) {
        return fail(ctx, ERROR_ALREADY_THREAD);
    }
    let fiber = current(memory);
    // The thread's fiber-local values stay; its stack fields are the
    // running fiber's already.
    if ctx.shared.borrow_mut().nt6.fibers.fibers.remove(&fiber).is_some() {
        if let Ok(block) = u32::try_from(fiber) {
            ctx.shared.borrow_mut().heap.free(block);
        }
    }
    let at = teb(memory) + teb_fields(wide(memory)).fiber_data;
    wr(memory, at, 0);
    set_fiber(memory, false);
    trace(|| format!("ConvertFiberToThread: {fiber:#x}"));
    1
}

/// A new fiber's stack: (commit, reserve) as Windows makes them, in a
/// program whose header says `header`.
pub fn stack_sizes(header: Header, commit: u64, reserve: u64) -> (u64, u64) {
    (header.commit_for(commit).next_multiple_of(PAGE), header.reserve_for(commit, reserve))
}

fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, commit: u64, reserve: u64, flags: u32, routine: u64, parameter: u64) -> u64 {
    if flags & !FIBER_FLAG_FLOAT_SWITCH != 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let header = ctx.shared.borrow().stack;
    let (commit, reserve) = stack_sizes(header, commit, reserve);
    let Some(base) = stack_alloc(ctx, memory, reserve) else { return fail(ctx, ERROR_NOT_ENOUGH_MEMORY) };
    let Some(fiber) = new_block(ctx, memory) else {
        stack_free(ctx, memory, base);
        return fail(ctx, ERROR_NOT_ENOUGH_MEMORY);
    };
    let top = base + reserve;
    let width = u64::from(memory.ptr_size());
    // FiberData, ExceptionList (the end of a 32-bit chain), StackBase,
    // StackLimit, DeallocationStack.
    let exception_list = if width == 8 { 0 } else { u64::from(u32::MAX) };
    for (index, value) in [parameter, exception_list, top, top - commit, base].into_iter().enumerate() {
        wr(memory, fiber + index as u64 * width, value);
    }
    let float = (width != 8 && flags & FIBER_FLAG_FLOAT_SWITCH != 0).then_some(FloatWords::NEW);
    let returned = crate::win32::kernel32::dynamic_thunk(ctx, "KERNEL32.dll", RETURNED).map_or(0, u64::from);
    let context = if memory.is_arm64() {
        let mut regs = FullRegisters { arm64_pc: routine, arm64_sp: top - 0x10, ..Default::default() };
        regs.arm64_x[0] = parameter;
        regs.arm64_x[30] = returned;
        Context::Full(regs)
    } else if width == 8 {
        // At the routine's first instruction: its return address at
        // [rsp], rsp % 16 == 8, its home space above.
        let rsp = top - 0x38;
        wr(memory, rsp, returned);
        let mut regs = FullRegisters { rip: routine, eflags: 0x202, mxcsr: 0x1F80, ..Default::default() };
        regs.gpr[1] = parameter;
        regs.gpr[4] = rsp;
        Context::Full(regs)
    } else {
        // stdcall: the return address, then the parameter.
        let esp = top - 0x10;
        wr(memory, esp, returned);
        wr(memory, esp + 4, parameter);
        Context::X86(Resume { eip: routine as u32, esp: esp as u32, ebp: 0, regs: Some([0; 6]), eflags: None })
    };
    let made = Fiber { context: Some(context), float, stack: Some((base, reserve)), fls: BTreeMap::new() };
    ctx.shared.borrow_mut().nt6.fibers.fibers.insert(fiber, made);
    trace(|| format!("CreateFiber({routine:#x}, {parameter:#x}): {fiber:#x}, stack {base:#x}+{reserve:#x} commit {commit:#x}"));
    set_error(ctx, 0);
    fiber
}

fn stack_alloc(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u64) -> Option<u64> {
    const MEM_COMMIT_RESERVE: u64 = 0x3000;
    const PAGE_READWRITE: u64 = 4;
    let at = super::alloc2::allocate(ctx, memory, "VirtualAlloc", &[0, size, MEM_COMMIT_RESERVE, PAGE_READWRITE]);
    (at != 0).then_some(at)
}

fn stack_free(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u64) {
    const MEM_RELEASE: u64 = 0x8000;
    let error = ctx.shared.borrow().last_error;
    super::alloc2::allocate(ctx, memory, "VirtualFree", &[base, 0, MEM_RELEASE]);
    set_error(ctx, error);
}

/// The registers the caller of a one-argument function goes on with once
/// it returns.
fn caller(memory: &mut dyn GuestMemory) -> Context {
    if wide(memory) {
        let mut regs = memory.full_registers().unwrap_or_default();
        if memory.is_arm64() {
            regs.arm64_pc = regs.arm64_x[30];
        } else {
            let rsp = regs.gpr[4];
            regs.rip = memory.read_u64_at(rsp).unwrap_or(0);
            regs.gpr[4] = rsp + 8;
        }
        Context::Full(regs)
    } else {
        let r = memory.registers().unwrap_or_default();
        let eip = memory.read_u32(r.esp).unwrap_or(0);
        Context::X86(Resume { eip, esp: r.esp.wrapping_add(8), ebp: r.ebp, regs: Some([r.eax, r.ebx, r.ecx, r.edx, r.esi, r.edi]), eflags: None })
    }
}

/// The FLS slots' values in the TEB (those not 0).
fn fls_values(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> BTreeMap<u32, u64> {
    let indices: Vec<u32> = ctx.shared.borrow().nt6.fibers.fls.keys().copied().collect();
    indices.into_iter().filter_map(|index| Some((index, fls_slot(memory, index)?))).filter(|&(_, value)| value != 0).collect()
}

fn fls_slot(memory: &mut dyn GuestMemory, index: u32) -> Option<u64> {
    let teb = teb(memory);
    if wide(memory) {
        (index < crate::win32::native::TLS_SLOTS).then(|| memory.read_u64_at(teb + u64::from(crate::win32::native::TEB_TLS_SLOTS + index * 8)).unwrap_or(0))
    } else {
        (index < crate::win32::native::TLS_SLOTS).then(|| u64::from(memory.read_u32_at(teb + 0xE10 + u64::from(index) * 4).unwrap_or(0)))
    }
}

/// The FLS slots set to a fiber's values (the others 0).
fn set_fls(ctx: &ApiContext, memory: &mut dyn GuestMemory, values: &BTreeMap<u32, u64>) {
    let indices: Vec<u32> = ctx.shared.borrow().nt6.fibers.fls.keys().copied().collect();
    let error = ctx.shared.borrow().last_error;
    for index in indices {
        let value = values.get(&index).copied().unwrap_or(0);
        if wide(memory) {
            if index < crate::win32::native::TLS_SLOTS {
                let _ = memory.write_u64_at(teb(memory) + u64::from(crate::win32::native::TEB_TLS_SLOTS + index * 8), value);
            }
        } else {
            // (A 32-bit TLS value is kept by OTW too: TlsSetValue's.)
            super::win32(ctx, memory, "KERNEL32.dll", "TlsSetValue", &[index, value as u32]);
        }
    }
    set_error(ctx, error);
}

fn switch(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u64) {
    if !ctx.shared.borrow().nt6.fibers.fibers.contains_key(&target) {
        trace(|| format!("SwitchToFiber({target:#x}): no such fiber"));
        return;
    }
    let running = current(memory);
    let context = caller(memory);
    let keeps_float = ctx.shared.borrow().nt6.fibers.fibers.get(&running).is_some_and(|fiber| fiber.float.is_some());
    let float = keeps_float.then(|| FloatWords::of(memory));
    let values = fls_values(ctx, memory);
    let known = {
        let mut shared = ctx.shared.borrow_mut();
        match shared.nt6.fibers.fibers.get_mut(&running) {
            Some(fiber) => {
                fiber.context = Some(context);
                fiber.float = float;
                fiber.fls = values;
                true
            }
            None => false,
        }
    };
    if known {
        move_stack_fields(memory, running, false);
    }
    let (next, float, values) = {
        let mut shared = ctx.shared.borrow_mut();
        let fiber = shared.nt6.fibers.fibers.get_mut(&target).expect("looked up above");
        (fiber.context.take(), fiber.float, std::mem::take(&mut fiber.fls))
    };
    let at = teb(memory) + teb_fields(wide(memory)).fiber_data;
    wr(memory, at, target);
    move_stack_fields(memory, target, true);
    set_fls(ctx, memory, &values);
    trace(|| format!("SwitchToFiber {running:#x} -> {target:#x}"));
    match next {
        Some(Context::Full(mut regs)) => {
            if memory.is_arm64() {
                // X18 is the thread's TEB, wherever the fiber last ran.
                regs.arm64_x[18] = teb(memory);
            }
            memory.request_resume_full(regs);
        }
        Some(Context::X86(resume)) => match float {
            Some(words) => {
                let regs = words.resumed(memory, resume);
                memory.request_resume_full(regs);
            }
            None => memory.request_resume(resume),
        },
        // The running fiber itself (no context kept: it was not ours).
        None => {}
    }
}

fn delete(ctx: &ApiContext, memory: &mut dyn GuestMemory, fiber: u64) {
    let Some(gone) = ctx.shared.borrow_mut().nt6.fibers.fibers.remove(&fiber) else {
        trace(|| format!("DeleteFiber({fiber:#x}): no such fiber"));
        return;
    };
    // Its fiber-local values' callbacks, in the slots' order.
    let callbacks = ctx.shared.borrow().nt6.fibers.fls.clone();
    for (index, value) in gone.fls {
        if let Some(&callback) = callbacks.get(&index).filter(|&&callback| callback != 0) {
            let _ = memory.call_guest_at(callback, &[value]);
        }
    }
    if let Some((base, _)) = gone.stack {
        stack_free(ctx, memory, base);
    }
    if let Ok(block) = u32::try_from(fiber) {
        ctx.shared.borrow_mut().heap.free(block);
    }
    trace(|| format!("DeleteFiber({fiber:#x})"));
}

/// FlsAlloc gave `index`, with `callback` (0 for none).
pub fn fls_allocated(ctx: &ApiContext, index: u32, callback: u64) {
    ctx.shared.borrow_mut().nt6.fibers.fls.insert(index, callback);
}

/// FlsFree gave `index` back.
pub fn fls_freed(ctx: &ApiContext, index: u32) {
    let mut shared = ctx.shared.borrow_mut();
    shared.nt6.fibers.fls.remove(&index);
    for fiber in shared.nt6.fibers.fibers.values_mut() {
        fiber.fls.remove(&index);
    }
}

fn trace(line: impl FnOnce() -> String) {
    if std::env::var_os("OTW_TRACE_FIBERS").is_some() {
        eprintln!("[fiber] {}", line());
    }
}

#[cfg(test)]
#[path = "fiber_tests.rs"]
mod tests;
