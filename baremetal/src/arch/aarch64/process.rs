//! AArch64 (`0xAA64`) Win32 user-mode process backend for [`crate::runner`]:
//! `svc #0` IAT thunks, `svc #1` callback return sentinel, `X18` TEB state,
//! AAPCS64 integer/NEON argument routing, CoW/DEP fault handling, ID-register
//! `MRS` emulation, and Windows ARM64 SEH exception frame delivery.

use alloc::boxed::Box;
use alloc::format;
use alloc::vec::Vec;
use core::arch::asm;

use otw_vm::kernel::context_arm64;
use otw_vm::kernel::eh;
use otw_vm::kernel::iat::{THUNK_BASE, THUNK_STRIDE};
use otw_vm::kernel::memory::{ApiOutcome, FullRegisters, Registers, Resume};
use otw_vm::kernel::pe::PeImage;
use otw_vm::kernel::syscall::widen;

use crate::runner::{ArchProcess, Runner, UserStep, CALLBACK_RETURN, PAGE};
use crate::user::{self, UserExit, UserRegs};

pub use crate::runner::{profile_report, report, run, run_started, Ended};

/// x86 programs' threads, under the interpreter (#1323).
#[path = "x86.rs"]
pub(crate) mod x86;

const INSN_SVC_0: u32 = 0xD400_0001;
const INSN_SVC_1: u32 = 0xD400_0021;

const STATUS_DATATYPE_MISALIGNMENT: u32 = 0x8000_0002;
const STATUS_BREAKPOINT: u32 = 0x8000_0003;
const STATUS_SINGLE_STEP: u32 = 0x8000_0004;
const STATUS_ILLEGAL_INSTRUCTION: u32 = 0xC000_001D;
const STATUS_FLOAT_INVALID_OPERATION: u32 = 0xC000_0090;

pub(crate) struct Arch;

impl ArchProcess for Arch {
    const IS_ARM64: bool = true;

    /// ARM64 programs, and 32-bit x86 (#1323) and x64 (#1338) ones under
    /// the interpreter.
    fn supports_image(_image: &PeImage) -> Result<(), &'static str> {
        Ok(())
    }

    fn write_thunks_and_sentinel(runner: &Runner) {
        if !runner.arm64() {
            return runner.write_x86_thunks();
        }
        let thunks = runner.entries.len() as u64 + 1;
        let thunk_bytes = thunks * THUNK_STRIDE as u64;
        let thunk_end = (THUNK_BASE as u64 + thunk_bytes + PAGE - 1) & !(PAGE - 1);
        runner.reserve(THUNK_BASE as u64, thunk_end - THUNK_BASE as u64);
        let mut code = Vec::with_capacity(thunk_bytes as usize);
        for _ in 0..thunks {
            code.extend_from_slice(&INSN_SVC_0.to_le_bytes());
        }
        runner.write(THUNK_BASE as u64, &code);
        runner.code.set((THUNK_BASE as u64, thunk_end));
        let mut page = THUNK_BASE as u64;
        while page < thunk_end {
            runner.space.allow_execute(page);
            page += PAGE;
        }

        runner.reserve(CALLBACK_RETURN, PAGE);
        runner.write(CALLBACK_RETURN, &INSN_SVC_1.to_le_bytes());
        runner.space.allow_execute(CALLBACK_RETURN);
    }

    fn init_peb64(_runner: &Runner, _peb: u64) {}

    fn set_thread_block(root: u64, _x64: bool, tib: u64) {
        let task = crate::sched::current();
        task.cr3 = root;
        task.compat = false;
        crate::sched::set_current_teb(tib);
        crate::paging::activate_root(root);
    }

    fn clear_thread_block() {
        x86::report();
        // Out of the interpreter's readers, if it stops in a run (#1356).
        x86::abandon_run();
        let task = crate::sched::current();
        task.cr3 = 0;
        crate::sched::set_current_teb(0);
        crate::paging::activate_root(crate::paging::page_table_root());
    }

    fn init_thread_regs(
        runner: &Runner,
        x64: bool,
        tib: u64,
        top: u64,
        entry: u64,
        param: Option<u64>,
        return_thunk: u64,
    ) -> UserRegs {
        if !runner.arm64() {
            return x86::init_thread_regs(runner, x64, tib, top, entry, param, return_thunk);
        }
        let sp = match param {
            Some(_) => (top - 0x40) & !0xF,
            None => top & !0xF,
        };
        let mut regs = UserRegs::new(true, entry, sp);
        if let Some(param) = param {
            regs.x[0] = param;
        }
        regs.x[18] = tib;
        regs.x[30] = return_thunk;
        regs
    }

    fn dll_init_caller(runner: &Runner, tib: u64, sp: u64) -> UserRegs {
        if !runner.arm64() {
            return x86::dll_init_caller(runner.x64, tib, sp);
        }
        let mut regs = UserRegs::new(true, 0, sp & !0xF);
        regs.x[18] = tib;
        regs
    }

    fn step_unlocked(runner: &Runner, regs: &mut UserRegs) -> bool {
        if regs.x86.is_some() {
            return x86::step_unlocked(runner, regs);
        }
        loop {
            user::run(regs);
            if regs.exit_kind == UserExit::Preempt as u64 {
                crate::sched::yield_now();
                if !runner.ending() && !runner.interrupted() {
                    continue;
                }
                return true;
            }
            let ec = (regs.esr >> 26) & 0x3F;
            let iss = regs.esr & 0x01FF_FFFF;
            if ec == 0x15 && (iss & 0xFFFF) == 0 {
                let thunk = regs.pc.wrapping_sub(4);
                let (code_start, code_end) = runner.code.get();
                let teb = if regs.x[18] != 0 { regs.x[18] } else { crate::sched::current_teb() };
                let args = [regs.x[0], regs.x[1], regs.x[2], regs.x[3], regs.x[4], regs.x[5], regs.x[6], regs.x[7]];
                if (code_start..code_end).contains(&thunk) {
                    if let Some((value, _)) = runner.lockless_call(thunk, teb, &args, None) {
                        regs.x[0] = value;
                        regs.pc = regs.x[30];
                        continue;
                    }
                }
                // A call that ends the process, noted before it waits for
                // the lock (#583).
                runner.note_exit_call(thunk, [regs.x[0], regs.x[1]], regs.sp);
            }
            return false;
        }
    }

    fn step_sync(runner: &Runner, regs: &mut UserRegs) -> UserStep {
        if regs.x86.is_some() {
            return x86::step_sync(runner, regs);
        }
        let ec = ((regs.esr >> 26) & 0x3F) as u8;
        let iss = (regs.esr & 0x01FF_FFFF) as u32;
        let _tag = (crate::profile::on() && matches!(ec, 0x20 | 0x24))
            .then(|| crate::sched::tagged(crate::profile::tag("[page fault]")));
        match ec {
            0x15 if (iss & 0xFFFF) == 1 && regs.pc.wrapping_sub(4) == CALLBACK_RETURN => UserStep::CallbackReturn(regs.x[0]),
            0x15 if (iss & 0xFFFF) == 1 => {
                regs.x[0] = 0xC000_001C;
                UserStep::Resume
            }
            0x15 => {
                let svc_addr = regs.pc.wrapping_sub(4);
                let imm16 = iss & 0xFFFF;
                let (code_start, code_end) = runner.code.get();
                if imm16 == 0 && (code_start..code_end).contains(&svc_addr) {
                    return UserStep::SystemCall { thunk: svc_addr };
                }
                let service = if imm16 == 0 { regs.x[8] as u32 } else { imm16 };
                match runner.syscalls.service_thunk(service) {
                    Some(thunk) => regs.pc = thunk,
                    None => regs.x[0] = 0xC000_001C,
                }
                UserStep::Resume
            }
            0x20 => {
                let ifsc = iss & 0x3F;
                if (ifsc & 0x3C) == 0x04
                    && (runner.space.is_mapped(regs.far) || runner.fault_in(regs.far))
                    && (!runner.space.keeps_data_from_running() || runner.may_run(regs, regs.far))
                {
                    return UserStep::Resume;
                }
                if (ifsc & 0x3C) == 0x0C && runner.may_run(regs, regs.far) {
                    return UserStep::Resume;
                }
                raise_fault(runner, regs, eh::STATUS_ACCESS_VIOLATION, &[8, regs.far])
            }
            0x24 => {
                let dfsc = iss & 0x3F;
                let wnr = (iss & (1 << 6)) != 0 && (iss & (1 << 8)) == 0;
                if dfsc == 0x21 {
                    return raise_fault(runner, regs, STATUS_DATATYPE_MISALIGNMENT, &[]);
                }
                if wnr && (dfsc & 0x3C) == 0x0C && runner.space.copy_on_write(regs.far) {
                    return UserStep::Resume;
                }
                if (dfsc & 0x3C) == 0x04
                    && (runner.space.is_mapped(regs.far) || runner.fault_in(regs.far))
                {
                    return UserStep::Resume;
                }
                // A guard page (#2073): the stack grows (the access
                // again), or the guard page's own exception.
                let far = regs.far;
                let code = match runner.guard_page(regs, far) {
                    Some(0) => return UserStep::Resume,
                    Some(code) => code,
                    None => eh::STATUS_ACCESS_VIOLATION,
                };
                raise_fault(runner, regs, code, &[u64::from(wnr), far])
            }
            0x3C if (iss & 0xFFFF) == eh::FAST_FAIL_BRK_ARM64 => {
                crate::log!("OTW kernel: {}", eh::fast_fail_message(regs.x[0], regs.pc));
                runner.end(Ended::Exited(eh::STATUS_STACK_BUFFER_OVERRUN));
                UserStep::Ended
            }
            0x30 | 0x38 | 0x3C => raise_fault(runner, regs, STATUS_BREAKPOINT, &[]),
            0x32 => raise_fault(runner, regs, STATUS_SINGLE_STEP, &[]),
            0x22 | 0x26 => raise_fault(runner, regs, STATUS_DATATYPE_MISALIGNMENT, &[]),
            0x28 | 0x2C => raise_fault(runner, regs, STATUS_FLOAT_INVALID_OPERATION, &[]),
            0x18 if emulate_el0_mrs(regs, iss) => UserStep::Resume,
            _ => raise_fault(runner, regs, STATUS_ILLEGAL_INSTRUCTION, &[]),
        }
    }

    fn exit_doing(regs: &UserRegs) -> &'static &'static str {
        static PREEMPT: &str = "[timer: back to the kernel]";
        static FAULT: &str = "[page fault]";
        static OTHER: &str = "[fault or callback return]";
        static X86: &str = "[x86 interpreter]";
        if regs.x86.is_some() {
            return &X86;
        }
        if regs.exit_kind == UserExit::Preempt as u64 {
            return &PREEMPT;
        }
        match ((regs.esr >> 26) & 0x3F) as u8 {
            0x20 | 0x24 => &FAULT,
            _ => &OTHER,
        }
    }

    fn stack_pointer(regs: &UserRegs) -> u64 {
        if regs.x86.is_some() {
            return x86::stack_pointer(regs);
        }
        regs.sp
    }

    fn set_pc(regs: &mut UserRegs, pc: u64) {
        if regs.x86.is_some() {
            return x86::set_pc(regs, pc);
        }
        regs.pc = pc;
    }

    fn return_value(regs: &UserRegs) -> u64 {
        if regs.x86.is_some() {
            return x86::return_value(regs);
        }
        regs.x[0]
    }

    fn read_return_address(runner: &Runner, regs: &UserRegs, _x64: bool) -> Option<u64> {
        if regs.x86.is_some() {
            return x86::read_return_address(runner, regs);
        }
        Some(regs.x[30])
    }

    fn read_arg(runner: &Runner, regs: &UserRegs, _x64: bool, index: usize) -> Option<u64> {
        if regs.x86.is_some() {
            return x86::read_arg(runner, regs, index);
        }
        if index < 8 {
            Some(regs.x[index])
        } else {
            runner.read_u64(regs.sp + ((index - 8) as u64) * 8)
        }
    }

    fn complete_call(regs: &mut UserRegs, _x64: bool, return_address: u64, outcome: &ApiOutcome) {
        if regs.x86.is_some() {
            return x86::complete_call(regs, return_address, outcome);
        }
        regs.x[0] = outcome.wide.unwrap_or_else(|| widen(outcome.value));
        regs.pc = return_address;
    }

    fn stepping(regs: &UserRegs) -> bool {
        regs.x86.is_some() && x86::stepping(regs)
    }

    fn raise_step(runner: &Runner, regs: &mut UserRegs) -> UserStep {
        x86::raise_step(runner, regs)
    }

    fn setup_callback(
        runner: &Runner,
        caller: &UserRegs,
        function: u64,
        args: &[u64],
        _ebp: Option<u64>,
        _ecx: Option<u64>,
    ) -> Box<UserRegs> {
        if caller.x86.is_some() {
            return x86::setup_callback(runner, caller, function, args, _ebp, _ecx);
        }
        let stack_slots = args.len().saturating_sub(8);
        let stack_bytes = ((stack_slots * 8 + 15) & !15) as u64;
        let sp = (caller.sp - 0x200 - stack_bytes) & !0xF;
        for (i, &value) in args.iter().skip(8).enumerate() {
            runner.write(sp + (i as u64) * 8, &value.to_le_bytes());
        }
        // The caller's frame record under the level's boundary (its
        // stack pointer): an exception walk out of the callback goes on at
        // the caller's return address from there (#560).
        let from = Self::to_full_registers(caller);
        let record = otw_vm::kernel::levels::arm64_level_record(caller.sp);
        runner.write(record, &otw_vm::kernel::levels::arm64_level_record_bytes(&from));
        let mut regs = Box::new(UserRegs::new(true, function, sp));
        regs.q = caller.q;
        regs.fpcr = caller.fpcr;
        regs.fpsr = caller.fpsr;
        // X19-X28 and FP as the caller had them, as Windows' code calling
        // back leaves them: a frame above the callback that unwinds through
        // its frame pointer finds it (#560, as x64's #541).
        let mut full = Self::to_full_registers(&regs);
        otw_vm::kernel::levels::inherit_nonvolatile_arm64(&mut full, &from);
        Self::from_full_registers(&mut regs, &full, 0, false);
        for (i, &value) in args.iter().take(8).enumerate() {
            regs.x[i] = value;
        }
        regs.x[18] = if caller.x[18] != 0 { caller.x[18] } else { runner.current_tib() };
        regs.x[30] = CALLBACK_RETURN;
        regs
    }

    fn longjmp_resume(regs: &UserRegs) -> Resume {
        if regs.x86.is_some() {
            return x86::longjmp_resume(regs);
        }
        Resume {
            eip: CALLBACK_RETURN as u32,
            esp: regs.sp as u32,
            ebp: regs.x[29] as u32,
            regs: None,
            eflags: None,
        }
    }

    fn xmm(regs: &UserRegs, index: usize) -> u64 {
        if regs.x86.is_some() {
            return x86::xmm(regs, index);
        }
        u64::from_le_bytes(regs.q[index.min(31)][..8].try_into().unwrap())
    }

    fn set_xmm0(regs: &mut UserRegs, bits: u64) {
        if regs.x86.is_some() {
            return x86::set_vector(regs, 0, bits);
        }
        regs.q[0][..8].copy_from_slice(&bits.to_le_bytes());
        regs.q[0][8..].fill(0);
    }

    /// AAPCS64: the floats in V0-V7 in their order, the others in X0-X7.
    fn float_args(runner: &Runner, args: &[u64], floats: &[bool]) -> (Vec<u64>, Vec<(usize, u64)>) {
        if !runner.arm64() {
            return x86::float_args(runner.x64, args, floats);
        }
        let (integers, vectors) = otw_vm::kernel::memory::split_arm64_args(args, floats);
        (integers, vectors.into_iter().take(8).enumerate().collect())
    }

    fn set_vector(regs: &mut UserRegs, index: usize, bits: u64) {
        if regs.x86.is_some() {
            return x86::set_vector(regs, index, bits);
        }
        let register = &mut regs.q[index.min(31)];
        register[..8].copy_from_slice(&bits.to_le_bytes());
        register[8..].fill(0);
    }

    /// AAPCS64: D0, the low 64 bits of V0.
    fn float_result(regs: &UserRegs, _x64: bool) -> u64 {
        if regs.x86.is_some() {
            return x86::float_result(regs);
        }
        Self::xmm(regs, 0)
    }

    fn to_registers(r: &UserRegs) -> Registers {
        if r.x86.is_some() {
            return x86::to_registers(r);
        }
        Registers {
            eax: r.x[0] as u32,
            ebx: r.x[19] as u32,
            ecx: r.x[1] as u32,
            edx: r.x[2] as u32,
            esi: r.x[20] as u32,
            edi: r.x[21] as u32,
            ebp: r.x[29] as u32,
            esp: r.sp as u32,
        }
    }

    fn to_full_registers(regs: &UserRegs) -> FullRegisters {
        if regs.x86.is_some() {
            return x86::to_full_registers(regs);
        }
        FullRegisters {
            arm64_x: regs.x,
            arm64_sp: regs.sp,
            arm64_pc: regs.pc,
            cpsr: (regs.pstate as u32) & 0xF000_0000,
            fpcr: regs.fpcr as u32,
            fpsr: regs.fpsr as u32,
            v: regs.q,
            ..FullRegisters::default()
        }
    }

    fn from_full_registers(regs: &mut UserRegs, full: &FullRegisters, teb: u64, with_pc: bool) {
        if regs.x86.is_some() {
            return x86::from_full_registers(regs, full, teb, with_pc);
        }
        regs.x = full.arm64_x;
        regs.x[18] = teb;
        regs.sp = full.arm64_sp;
        if with_pc {
            regs.pc = full.arm64_pc;
            regs.pstate = (full.cpsr as u64) & 0xF000_0000;
        }
        regs.fpcr = full.fpcr as u64;
        regs.fpsr = full.fpsr as u64;
        regs.q = full.v;
    }

    fn resume_from_full(regs: &UserRegs, registers: &FullRegisters) -> Resume {
        if regs.x86.is_some() {
            return x86::resume_from_full(registers);
        }
        Resume {
            eip: registers.arm64_pc as u32,
            esp: registers.arm64_sp as u32,
            ebp: registers.arm64_x[29] as u32,
            regs: None,
            eflags: None,
        }
    }

    fn apply_resume(regs: &mut UserRegs, teb: u64, resume: Resume, full: Option<FullRegisters>) {
        if regs.x86.is_some() {
            return x86::apply_resume(regs, teb, resume, full);
        }
        match full {
            Some(full) => Self::from_full_registers(regs, &full, teb, true),
            None => {
                if let Some([eax, ebx, ecx, edx, esi, edi]) = resume.regs {
                    regs.x[0] = eax as u64;
                    regs.x[19] = ebx as u64;
                    regs.x[1] = ecx as u64;
                    regs.x[2] = edx as u64;
                    regs.x[20] = esi as u64;
                    regs.x[21] = edi as u64;
                }
                regs.sp = resume.esp as u64;
                regs.x[29] = resume.ebp as u64;
                regs.pc = resume.eip as u64;
                regs.x[18] = teb;
            }
        }
    }
}

fn emulate_el0_mrs(regs: &mut UserRegs, iss: u32) -> bool {
    if (iss & 1) == 0 {
        return false;
    }
    let op0 = (iss >> 20) & 3;
    let op2 = (iss >> 17) & 7;
    let op1 = (iss >> 14) & 7;
    let crn = (iss >> 10) & 0xF;
    let rt = ((iss >> 5) & 0x1F) as usize;
    let crm = (iss >> 1) & 0xF;
    if op0 != 3 || op1 != 0 || crn != 0 {
        return false;
    }
    let Some(value) = id_register(crm, op2) else { return false };
    if rt < 31 {
        regs.x[rt] = value;
    }
    regs.pc = regs.pc.wrapping_add(4);
    true
}

/// The processor's registers as a program reads them (with `mrs`, which
/// [`emulate_el0_mrs`] answers, and CTR_EL0, which it reads itself): what
/// Windows on ARM's CentralProcessor key, IsProcessorFeaturePresent and
/// SYSTEM_INFO tell programs of (#1345).
pub fn id_registers() -> otw_vm::kernel::processor::ArmRegisters {
    let id = |crm, op2| id_register(crm, op2).unwrap_or(0);
    let ctr: u64;
    unsafe { asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack, preserves_flags)) };
    otw_vm::kernel::processor::ArmRegisters {
        midr: id(0, 0),
        pfr0: id(4, 0),
        pfr1: id(4, 1),
        isar0: id(6, 0),
        isar1: id(6, 1),
        mmfr0: id(7, 0),
        mmfr1: id(7, 1),
        mmfr2: id(7, 2),
        ctr,
    }
}

/// The ID register `mrs` names by (CRm, op2) under op0 3, op1 0, CRn 0, as
/// a program is given it: SVE (ID_AA64PFR0_EL1[35:32]) and pointer
/// authentication (ID_AA64ISAR1_EL1's APA, API, GPA, GPI) left out, those
/// OTW does not offer read as zero.
fn id_register(crm: u32, op2: u32) -> Option<u64> {
    let value: u64 = match (crm, op2) {
        (0, 0) => {
            let v: u64;
            unsafe { asm!("mrs {}, midr_el1", out(reg) v, options(nomem, nostack, preserves_flags)) };
            v
        }
        (0, 6) => 0,
        (4, 0) => {
            let v: u64;
            unsafe { asm!("mrs {}, id_aa64pfr0_el1", out(reg) v, options(nomem, nostack, preserves_flags)) };
            v & !(0xFu64 << 32)
        }
        (6, 0) => {
            let v: u64;
            unsafe { asm!("mrs {}, id_aa64isar0_el1", out(reg) v, options(nomem, nostack, preserves_flags)) };
            v
        }
        (6, 1) => {
            let v: u64;
            unsafe { asm!("mrs {}, id_aa64isar1_el1", out(reg) v, options(nomem, nostack, preserves_flags)) };
            v & !0xFF00_0FF0u64
        }
        (7, 0) => {
            let v: u64;
            unsafe { asm!("mrs {}, id_aa64mmfr0_el1", out(reg) v, options(nomem, nostack, preserves_flags)) };
            v
        }
        (7, 1) => {
            let v: u64;
            unsafe { asm!("mrs {}, id_aa64mmfr1_el1", out(reg) v, options(nomem, nostack, preserves_flags)) };
            v
        }
        (4..=7, _) => 0,
        _ => return None,
    };
    Some(value)
}

fn raise_fault(runner: &Runner, regs: &mut UserRegs, code: u32, params: &[u64]) -> UserStep {
    let at = regs.pc;
    let (ec_name, ec, iss) = crate::arch::tables::esr_summary(regs.esr);
    let insn = runner.read_u32(at).unwrap_or(0);
    crate::log!("OTW kernel: {ec_name} (EC={ec:#04x}, ISS={iss:#x}) at {at:#x} ({:#x})", regs.far);
    runner.log_fault_context(
        at,
        regs.far,
        regs.sp,
        &[("x0", regs.x[0]), ("x1", regs.x[1]), ("x2", regs.x[2]), ("x8", regs.x[8]), ("lr", regs.x[30])],
    );
    crate::log!(
        "[eh] insn {insn:#010x} sp {:#x} x0 {:#x} x1 {:#x} x29 {:#x} lr {:#x} esr {:#x}",
        regs.sp, regs.x[0], regs.x[1], regs.x[29], regs.x[30], regs.esr
    );
    if runner.dispatcher == 0 {
        return runner.fail_step(format!("{ec_name} at {at:#x}"));
    }
    let mut full = Arch::to_full_registers(regs);
    full.arm64_pc = at;
    let sp = full.arm64_sp;
    let alloc_bytes = (0x200 + context_arm64::RECORD_SIZE + context_arm64::CONTEXT_SIZE) as u64;
    let base = sp.wrapping_sub(alloc_bytes) & !0xF;
    let record = base + 0x30;
    let context = (record + context_arm64::RECORD_SIZE as u64 + 15) & !15;
    let written = runner.write(record, &context_arm64::record(code, 0, at, params))
        && runner.write(context, &context_arm64::encode(&full));
    if !written {
        return runner.fail_step(format!("{ec_name} at {at:#x} (cannot raise it)"));
    }
    regs.sp = base;
    regs.x[0] = record;
    regs.x[1] = context;
    regs.x[30] = at;
    regs.pc = runner.dispatcher;
    UserStep::Resume
}
