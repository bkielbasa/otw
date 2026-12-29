//! Faults: what stopped the engine and its delivery to the program's handlers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A hardware fault to deliver as a Win32 exception.
#[derive(Clone, Copy, Debug)]
pub(super) struct Fault {
    pub(super) code: u32,
    /// The faulting instruction: its full address, above 4 GiB too in a
    /// 64-bit program (#565).
    pub(super) pc: u64,
    /// The record's ExceptionAddress: `pc`, but for `int 2Dh` (#2301).
    pub(super) address: u64,
    /// ExceptionInformation: for access violations, 0 = read / 1 = write
    /// and the inaccessible address.
    pub(super) params: [u64; 2],
    pub(super) param_count: u32,
}

impl Fault {
    /// The exception `code` without parameters at `pc`.
    pub(super) fn plain(code: u32, pc: u64) -> Self {
        Fault { code, pc, address: pc, params: [0, 0], param_count: 0 }
    }

    pub(super) fn describe(&self) -> String {
        match self.code {
            crate::eh::STATUS_ACCESS_VIOLATION => format!(
                "access violation {} {:#010x} at {:#010x}",
                match self.params[0] {
                    1 => "writing",
                    8 => "executing",
                    _ => "reading",
                },
                self.params[1],
                self.pc
            ),
            crate::eh::STATUS_INTEGER_DIVIDE_BY_ZERO => {
                format!("integer divide by zero at {:#010x}", self.pc)
            }
            code => format!("exception {code:#010x} at {:#010x}", self.pc),
        }
    }
}

/// Where a fault is: the full RIP in a 64-bit engine, EIP in a 32-bit one.
/// Reading EIP in a 64-bit engine gives RIP's low 32 bits, so code above
/// 4 GiB (JIT code, images based high) faulted "at" an alias (#565).
pub(super) fn fault_pc(uc: &Unicorn<'_, ()>) -> u64 {
    uc.pc_read().unwrap_or(0)
}

/// EXCEPTION_SINGLE_STEP: the trap flag's step done, EIP after it.
pub(super) use crate::traps::STATUS_SINGLE_STEP;

/// A 64-bit fault's frame below the faulting one: the return address (the
/// faulting instruction), the EXCEPTION_RECORD and the CONTEXT, all with
/// the fault's full address, and where each is.
pub(super) struct FaultFrame64 {
    pub(super) base: u64,
    pub(super) record: u64,
    pub(super) context: u64,
    pub(super) writes: Vec<(u64, Vec<u8>)>,
}

pub(super) fn fault_frame64(fault: &Fault, mut full: memory::FullRegisters) -> FaultFrame64 {
    use crate::context64;
    full.rip = fault.pc;
    let rsp = full.gpr[4];
    let base = rsp.wrapping_sub((0x200 + context64::RECORD_SIZE + context64::CONTEXT_SIZE) as u64) & !0xF;
    let record = base + 0x30;
    let context = (record + context64::RECORD_SIZE as u64 + 15) & !15;
    let params: Vec<u64> = fault.params.iter().take(fault.param_count as usize).copied().collect();
    let writes = vec![
        (record, context64::record(fault.code, 0, fault.address, &params)),
        (context, context64::encode(&full)),
        (base, fault.pc.to_le_bytes().to_vec()),
    ];
    FaultFrame64 { base, record, context, writes }
}

/// A read or write that faulted on a guard page (#2073), taken as the
/// subsystem says Windows takes it (`SystemCalls::guard_page`): None when
/// the stack grew (the instruction pointer back at the access, to make it
/// again), else the fault to raise (a guard page's own code).
fn guard_page(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, fault: Fault) -> Option<Fault> {
    let access = fault.code == crate::eh::STATUS_ACCESS_VIOLATION && fault.param_count == 2 && fault.params[0] != 8;
    let syscalls = if access { state.borrow().subsystem.clone() } else { None };
    let Some(calls) = syscalls else { return Some(fault) };
    let answer = {
        let mut memory = UnicornGuestMemory { uc, run: Some(state) };
        calls.guard_page(&mut memory, fault.params[1])
    };
    match answer {
        None => Some(fault),
        Some(0) => {
            let reg = if state.borrow().x64 { Reg::RIP } else { Reg::EIP };
            let _ = uc.reg_write(reg, fault.pc);
            None
        }
        Some(code) => Some(Fault { code, ..fault }),
    }
}

/// Raise the pending fault in the guest, as Windows does: push an
/// EXCEPTION_RECORD and CONTEXT for the faulting instruction onto the
/// thread's stack and continue in the exception dispatcher, which walks the
/// SEH chain. Returns false when there is nothing to deliver.
pub(super) fn deliver_fault(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) -> bool {
    use crate::eh::*;
    let (fault, dispatcher) = {
        let mut run = state.borrow_mut();
        if run.error.is_some() || run.exit_code.is_some() {
            return false;
        }
        match run.fault.take() {
            Some(fault) => (fault, run.dispatcher),
            None => return false,
        }
    };
    // (What a resume under the trap flag left for the end of a call.)
    state.borrow_mut().stepping = false;
    let Some(fault) = guard_page(uc, state, fault) else {
        // The stack grew: the access again.
        return true;
    };
    // The dispatcher runs with `traps::handler_eflags`; whether the
    // context says the trap flag was on is `traps::context_eflags`'
    // (`rtl1445.c` round 3, #1562, `trap2301.c`, #2301). (Unicorn leaves
    // it on where a CPU's delivery clears it.)
    let stopped_with = uc.reg_read(Reg::EFLAGS).unwrap_or(0x202);
    let handlers = crate::traps::handler_eflags(stopped_with);
    if handlers != stopped_with {
        let _ = uc.reg_write(Reg::EFLAGS, handlers);
    }
    {
        let rsp = stack_pointer(uc);
        let mut ret = [0u8; 8];
        let _ = uc.mem_read(rsp, &mut ret[..if state.borrow().x64 { 8 } else { 4 }]);
        let thread = { let s = state.borrow(); s.running.last().copied().unwrap_or_else(|| s.process.first_thread()) };
        eprintln!(
            "[eh] {} ({}, thread {thread}, rsp {rsp:#x}, [rsp] {:#x})",
            fault.describe(),
            std::thread::current().name().unwrap_or("main"),
            u64::from_le_bytes(ret)
        );
    }
    if state.borrow().x64 {
        // x64: the record and context below the faulting frame; the
        // dispatcher gets them in RCX and RDX.
        let mut full = read_full(uc);
        full.eflags = crate::traps::context_eflags(fault.code, stopped_with, true);
        let frame = fault_frame64(&fault, full);
        let delivered = frame
            .writes
            .iter()
            .try_for_each(|(at, bytes)| uc.mem_write(*at, bytes))
            .and_then(|()| uc.reg_write(Reg::RSP, frame.base))
            .and_then(|()| uc.reg_write(Reg::RCX, frame.record))
            .and_then(|()| uc.reg_write(Reg::RDX, frame.context))
            .and_then(|()| uc.reg_write(Reg::RIP, dispatcher as u64));
        if dispatcher == 0 || delivered.is_err() {
            state.borrow_mut().error = Some(format!("{} (cannot raise it)", fault.describe()));
            return false;
        }
        return true;
    }
    let read = |uc: &Unicorn<'_, ()>, register| uc.reg_read(register).unwrap_or(0) as u32;
    let esp = read(uc, Reg::ESP);
    if std::env::var_os("OTW_TRACE_FAULTS").is_some() {
        let mut words = [0u8; 32];
        let _ = uc.mem_read(esp as u64, &mut words);
        let stack: Vec<String> = words.chunks(4).map(|w| format!("{:08x}", u32::from_le_bytes([w[0], w[1], w[2], w[3]]))).collect();
        eprintln!(
            "[eh] eax={:08x} ebx={:08x} ecx={:08x} edx={:08x} esi={:08x} edi={:08x} ebp={:08x} esp={esp:08x} stack {}",
            read(uc, Reg::EAX), read(uc, Reg::EBX), read(uc, Reg::ECX), read(uc, Reg::EDX),
            read(uc, Reg::ESI), read(uc, Reg::EDI), read(uc, Reg::EBP), stack.join(" ")
        );
    }
    // Below the faulting frame: return address, &record, &context, record, context.
    let base = esp.wrapping_sub(0x40 + 12 + RECORD_SIZE + CONTEXT_SIZE) & !0xF;
    // The faulting thread's own stack (its TIB holds the bounds).
    let (stack_base, stack_top) = {
        let tib = current_tib(&state.borrow());
        let mut bounds = [0u8; 8];
        let _ = uc.mem_read(tib as u64 + 4, &mut bounds);
        let top = u32::from_le_bytes([bounds[0], bounds[1], bounds[2], bounds[3]]);
        let bottom = u32::from_le_bytes([bounds[4], bounds[5], bounds[6], bounds[7]]);
        (bottom, top)
    };
    if dispatcher == 0 || !(stack_base + 0x1000..stack_top).contains(&base) {
        state.borrow_mut().error = Some(format!(
            "{} (cannot raise it: stack overflow)",
            fault.describe()
        ));
        return false;
    }
    let (record, context) = (base + 12, base + 12 + RECORD_SIZE);
    let mut frame = vec![0u8; (12 + RECORD_SIZE + CONTEXT_SIZE) as usize];
    let mut put = |offset: u32, value: u32| {
        frame[offset as usize..offset as usize + 4].copy_from_slice(&value.to_le_bytes());
    };
    put(0, fault.pc as u32);
    put(4, record);
    put(8, context);
    put(12, fault.code);
    put(12 + 12, fault.address as u32);
    put(12 + 16, fault.param_count);
    put(12 + 20, fault.params[0] as u32);
    put(12 + 24, fault.params[1] as u32);
    let c = 12 + RECORD_SIZE;
    put(c, 0x0001_0007); // CONTEXT_FULL
    for (offset, register) in [
        (CTX_EDI, Reg::EDI),
        (CTX_ESI, Reg::ESI),
        (CTX_EBX, Reg::EBX),
        (CTX_EDX, Reg::EDX),
        (CTX_ECX, Reg::ECX),
        (CTX_EAX, Reg::EAX),
        (CTX_EBP, Reg::EBP),
        (CTX_ESP, Reg::ESP),
    ] {
        put(c + offset, read(uc, register));
    }
    put(c + CTX_EFLAGS, crate::traps::context_eflags(fault.code, stopped_with, false) as u32);
    put(c + CTX_EIP, fault.pc as u32);
    put(c + 0xBC, CODE_SELECTOR);
    put(c + 0xC8, DATA_SELECTOR);
    let delivered = uc
        .mem_write(base as u64, &frame)
        .and_then(|()| uc.reg_write(Reg::ESP, base as u64))
        .and_then(|()| uc.reg_write(Reg::EIP, dispatcher as u64));
    if delivered.is_err() {
        state.borrow_mut().error = Some(format!("{} (cannot raise it)", fault.describe()));
        return false;
    }
    true
}
