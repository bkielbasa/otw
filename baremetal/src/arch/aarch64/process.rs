//! AArch64 Win32 user-mode process backend for [`crate::runner`].
//!
//! Full EL0 entry/exit (`otw_enter_user` / `otw_leave_user`) and synchronous
//! `svc` / fault handling land in the next step; [`Arch::supports_image`]
//! gates user-mode execution until then while exercising the shared runner on
//! both UEFI targets.

use alloc::boxed::Box;
use alloc::format;
use alloc::vec::Vec;

use otw_vm::kernel::iat::{THUNK_BASE, THUNK_STRIDE};
use otw_vm::kernel::memory::{ApiOutcome, FullRegisters, Registers, Resume};
use otw_vm::kernel::pe::PeImage;
use otw_vm::kernel::syscall::widen;

use crate::runner::{ArchProcess, Runner, UserStep, CALLBACK_RETURN, PAGE};
use crate::user::{self, UserRegs};

pub use crate::runner::{profile_report, report, run, Ended};

const INSN_SVC_0: u32 = 0xD400_0001;
const INSN_SVC_1: u32 = 0xD400_0021;

pub(crate) struct Arch;

impl ArchProcess for Arch {
    const IS_ARM64: bool = true;

    fn supports_image(image: &PeImage) -> Result<(), &'static str> {
        if !image.is_arm64() {
            return Err("x86/x64 Windows programs on ARM64 come in a later milestone.");
        }
        Err("Windows programs on ARM64 come in the next milestone.")
    }

    fn write_thunks_and_sentinel(runner: &Runner) {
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

        runner.reserve(CALLBACK_RETURN, PAGE);
        runner.write(CALLBACK_RETURN, &INSN_SVC_1.to_le_bytes());
    }

    fn init_peb64(_runner: &Runner, _peb: u64) {}

    fn set_thread_block(root: u64, _x64: bool, tib: u64) {
        let task = crate::sched::current();
        task.cr3 = root;
        task.compat = false;
        task.gs_base = tib;
    }

    fn clear_thread_block() {
        let task = crate::sched::current();
        task.cr3 = 0;
        task.fs_base = 0;
        task.gs_base = 0;
        crate::paging::activate_root(crate::paging::page_table_root());
    }

    fn init_thread_regs(
        _runner: &Runner,
        _x64: bool,
        tib: u64,
        top: u64,
        entry: u64,
        param: Option<u64>,
        return_thunk: u64,
    ) -> UserRegs {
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

    fn dll_init_caller(_x64: bool, tib: u64, sp: u64) -> UserRegs {
        let mut regs = UserRegs::new(true, 0, sp);
        regs.x[18] = tib;
        regs
    }

    fn step_unlocked(runner: &Runner, regs: &mut UserRegs) -> bool {
        loop {
            user::run(regs);
            let ec = (regs.esr >> 26) & 0x3F;
            let iss = regs.esr & 0x01FF_FFFF;
            if ec == 0x15 && (iss & 0xFFFF) == 0 {
                let thunk = regs.pc.wrapping_sub(4);
                let (code_start, code_end) = runner.code.get();
                let args = [regs.x[0], regs.x[1], regs.x[2], regs.x[3]];
                if (code_start..code_end).contains(&thunk) {
                    if let Some((value, _)) = runner.lockless_call(thunk, regs.x[18], &args, None) {
                        regs.x[0] = value;
                        regs.pc = regs.x[30];
                        continue;
                    }
                }
            }
            return false;
        }
    }

    fn step_sync(runner: &Runner, regs: &mut UserRegs) -> UserStep {
        let ec = (regs.esr >> 26) & 0x3F;
        let iss = regs.esr & 0x01FF_FFFF;
        match ec {
            0x15 if (iss & 0xFFFF) == 1 => UserStep::CallbackReturn(regs.x[0]),
            0x15 => {
                let svc_addr = regs.pc.wrapping_sub(4);
                let (code_start, code_end) = runner.code.get();
                if (iss & 0xFFFF) == 0 && (code_start..code_end).contains(&svc_addr) {
                    return UserStep::SystemCall { thunk: svc_addr };
                }
                let service = if (iss & 0xFFFF) >= 2 { (iss & 0xFFFF) as u32 } else { regs.x[8] as u32 };
                match runner.syscalls.service_thunk(service) {
                    Some(thunk) => regs.pc = thunk,
                    None => regs.x[0] = 0xC000_001C,
                }
                UserStep::Resume
            }
            0x20 if runner.may_run(regs, regs.far) => UserStep::Resume,
            0x24 if (iss & (1 << 6)) != 0 && runner.space.copy_on_write(regs.far) => UserStep::Resume,
            0x24 if runner.space.is_mapped(regs.far) || runner.fault_in(regs.far) => UserStep::Resume,
            0x3C if (iss & 0xFFFF) == 0xF003 => {
                runner.end(Ended::Exited(0xC000_0409));
                UserStep::Ended
            }
            _ => {
                let insn = runner.read_u32(regs.pc).unwrap_or(0);
                runner.log_fault_context(regs.pc, regs.far, regs.sp, &[("x0", regs.x[0]), ("x1", regs.x[1])]);
                crate::log!(
                    "[eh] insn {insn:#010x} sp {:#x} x0 {:#x} x1 {:#x} lr {:#x} esr {:#x}",
                    regs.sp, regs.x[0], regs.x[1], regs.x[30], regs.esr
                );
                runner.fail_step(format!("ARM64 user exception EC={ec:#x} at {:#x}", regs.pc))
            }
        }
    }

    fn exit_doing(regs: &UserRegs) -> &'static &'static str {
        static FAULT: &str = "[page fault]";
        static OTHER: &str = "[fault or callback return]";
        match (regs.esr >> 26) & 0x3F {
            0x20 | 0x24 => &FAULT,
            _ => &OTHER,
        }
    }

    fn stack_pointer(regs: &UserRegs) -> u64 {
        regs.sp
    }

    fn set_pc(regs: &mut UserRegs, pc: u64) {
        regs.pc = pc;
    }

    fn return_value(regs: &UserRegs) -> u64 {
        regs.x[0]
    }

    fn read_return_address(_runner: &Runner, regs: &UserRegs, _x64: bool) -> Option<u64> {
        Some(regs.x[30])
    }

    fn read_arg(runner: &Runner, regs: &UserRegs, _x64: bool, index: usize) -> Option<u64> {
        if index < 8 {
            Some(regs.x[index])
        } else {
            runner.read_u64(regs.sp + ((index - 8) as u64) * 8)
        }
    }

    fn complete_call(regs: &mut UserRegs, _x64: bool, return_address: u64, outcome: &ApiOutcome) {
        regs.x[0] = outcome.wide.unwrap_or_else(|| widen(outcome.value));
        regs.pc = return_address;
    }

    fn setup_callback(
        runner: &Runner,
        caller: &UserRegs,
        function: u64,
        args: &[u64],
        _ebp: Option<u64>,
        _ecx: Option<u64>,
    ) -> Box<UserRegs> {
        let stack_slots = args.len().saturating_sub(8);
        let stack_bytes = ((stack_slots * 8 + 15) & !15) as u64;
        let sp = (caller.sp - 0x200 - stack_bytes) & !0xF;
        for (i, &value) in args.iter().skip(8).enumerate() {
            runner.write(sp + (i as u64) * 8, &value.to_le_bytes());
        }
        let mut regs = Box::new(UserRegs::new(true, function, sp));
        regs.q = caller.q;
        for (i, &value) in args.iter().take(8).enumerate() {
            regs.x[i] = value;
        }
        regs.x[18] = if caller.x[18] != 0 { caller.x[18] } else { runner.current_tib() };
        regs.x[30] = CALLBACK_RETURN;
        regs
    }

    fn longjmp_resume(regs: &UserRegs) -> Resume {
        Resume {
            eip: CALLBACK_RETURN as u32,
            esp: regs.sp as u32,
            ebp: regs.x[29] as u32,
            regs: None,
        }
    }

    fn xmm(regs: &UserRegs, index: usize) -> u64 {
        regs.q[index.min(31)][0]
    }

    fn set_xmm0(regs: &mut UserRegs, bits: u64) {
        regs.q[0][0] = bits;
    }

    fn to_registers(r: &UserRegs) -> Registers {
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
        let mut v = [[0u8; 16]; 32];
        for (i, q) in regs.q.iter().enumerate() {
            v[i][..8].copy_from_slice(&q[0].to_le_bytes());
            v[i][8..].copy_from_slice(&q[1].to_le_bytes());
        }
        FullRegisters {
            arm64_x: regs.x,
            arm64_sp: regs.sp,
            arm64_pc: regs.pc,
            cpsr: regs.pstate as u32,
            v,
            ..FullRegisters::default()
        }
    }

    fn from_full_registers(regs: &mut UserRegs, full: &FullRegisters, teb: u64, with_pc: bool) {
        regs.x = full.arm64_x;
        regs.x[18] = teb;
        regs.sp = full.arm64_sp;
        if with_pc {
            regs.pc = full.arm64_pc;
            regs.pstate = (full.cpsr as u64) & 0xF000_0000;
        }
        for (i, bytes) in full.v.iter().enumerate() {
            regs.q[i][0] = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            regs.q[i][1] = u64::from_le_bytes(bytes[8..].try_into().unwrap());
        }
    }

    fn resume_from_full(registers: &FullRegisters) -> Resume {
        Resume {
            eip: registers.arm64_pc as u32,
            esp: registers.arm64_sp as u32,
            ebp: registers.arm64_x[29] as u32,
            regs: None,
        }
    }

    fn apply_resume(regs: &mut UserRegs, teb: u64, resume: Resume, full: Option<FullRegisters>) {
        match full {
            Some(full) => Self::from_full_registers(regs, &full, teb, true),
            None => {
                regs.sp = resume.esp as u64;
                regs.x[29] = resume.ebp as u64;
                regs.pc = resume.eip as u64;
                regs.x[18] = teb;
            }
        }
    }
}
