//! A thread's FPCR and FPSR (#2426): what a system call sets is what the
//! program's next instruction has, what a callback leaves is the thread's
//! after it, and a new thread has neither its maker's rounding nor its
//! flags. As Windows on ARM (`fp2426.c`: its `callback` and `fpstart`
//! lines).

use super::*;
use crate::memory::ApiOutcome;
use crate::pe::ImportName;
use crate::syscall::Args;

const CODE: u64 = 0x0040_0000;
const CALLBACK: u32 = CODE as u32 + 0x100;
const STACK: u64 = 0x0050_0000;
const TOP: u64 = STACK + 0x8000;
const SET: u32 = THUNK_BASE;
const BACK: u32 = THUNK_BASE + crate::iat::THUNK_STRIDE;

/// Rounding up and down, and an inexact result.
const UP: u32 = 0x0040_0000;
const DOWN: u32 = 0x0080_0000;
const INEXACT: u32 = 0x10;
const DIVISION: u32 = 0x02;

/// `Set`: FPCR to round up, through the registers of the call. `Back`:
/// the program's callback called twice.
struct Calls;

impl SystemCalls for Calls {
    fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
        Some(0)
    }

    fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, _args: &Args, _caller: u32) -> Option<ApiOutcome> {
        if name.as_str()? == "Set" {
            let mut registers = memory.full_registers()?;
            registers.fpcr = UP;
            memory.set_full_registers(&registers);
            return Some(ApiOutcome::new(7, 0));
        }
        // The first starts with the caller's words, the next with what
        // the first left.
        assert_eq!(memory.call_guest_wide(CALLBACK, &[]), Some(u64::from(UP)));
        assert_eq!(memory.call_guest_wide(CALLBACK, &[]), Some(u64::from(DOWN)));
        Some(ApiOutcome::new(9, 0))
    }
}

fn words(code: &[u32]) -> Vec<u8> {
    code.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// `movz x16, thunk; movk x16, thunk >> 16; blr x16`.
fn call_of(thunk: u32) -> [u32; 3] {
    [0xD280_0010 | (thunk & 0xFFFF) << 5, 0xF2A0_0010 | (thunk >> 16) << 5, 0xD63F_0200]
}

/// Runs `test` on a CPU with `code` at [`CODE`].
fn with_program(code: &[u32], test: impl FnOnce(&mut Unicorn<'_, ()>, &Rc<RefCell<RunState<'_>>>)) {
    let process = ProcessShared::new(false);
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.reg_write(Reg::CPACR_EL1, CPACR_FPEN_ALL).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
    map_in(&mut uc, &state, THUNK_BASE as u64, 0x1000).unwrap();
    uc.mem_write(THUNK_BASE as u64, &crate::thunk::Width::Arm64.page()).unwrap();
    uc.mem_write(CODE, &words(code)).unwrap();
    // The callback: mrs x0, fpcr; movz x1, DOWN >> 16, lsl 16; msr fpcr, x1;
    // movz x1, DIVISION; msr fpsr, x1; ret
    uc.mem_write(CALLBACK.into(), &words(&[0xD53B_4400, 0xD2A0_1001, 0xD51B_4401, 0xD280_0041, 0xD51B_4421, 0xD65F_03C0])).unwrap();
    let entry = |name: &str, thunk_va| crate::iat::IatEntry { dll: "KERNEL32.dll".into(), name: ImportName::ByName(name.into()), slot_va: 0, thunk_va };
    let iat = crate::iat::Iat::from_entries(vec![entry("Set", SET), entry("Back", BACK)]);
    install_hooks(&mut uc, &state, &iat, Rc::new(Calls), THUNK_BASE + 0x1000).unwrap();
    uc.reg_write(Reg::SP, TOP).unwrap();
    test(&mut uc, &state);
    process.space.detach(cursor);
}

#[test]
fn a_call_that_sets_the_rounding_sets_the_program_s_own() {
    // fmov d0, #1.0; fmov d1, #3.0; stp x29, x30, [sp, #-16]!; Set();
    // fdiv d0, d0, d1; ldp x29, x30, [sp], #16; ret
    let set = call_of(SET);
    let code = [0x1E6E_1000, 0x1E61_1001, 0xA9BF_7BFD, set[0], set[1], set[2], 0x1E61_1800, 0xA8C1_7BFD, 0xD65F_03C0];
    with_program(&code, |uc, state| {
        let mut memory = Arm64GuestMemory { uc, run: Some(state) };
        // The call's own result is not in the way of its registers'.
        assert_eq!(memory.call_guest_float(CODE, &[], &[]), Some((7, 0x3FD5_5555_5555_5556)));
        // The words are the thread's now, the exception raised among them.
        assert_eq!((uc.reg_read(Reg::FPCR).unwrap() as u32, uc.reg_read(Reg::FPSR).unwrap() as u32), (UP, INEXACT));
    });
}

#[test]
fn what_a_callback_leaves_in_fpcr_and_fpsr_is_the_thread_s_after_it() {
    // stp x29, x30, [sp, #-16]!; Set(); Back(); mrs x0, fpcr; mrs x1, fpsr;
    // orr x0, x0, x1; ldp x29, x30, [sp], #16; ret
    let (set, back) = (call_of(SET), call_of(BACK));
    let code = [
        0xA9BF_7BFD, set[0], set[1], set[2], back[0], back[1], back[2], 0xD53B_4400, 0xD53B_4421, 0xAA01_0000, 0xA8C1_7BFD, 0xD65F_03C0,
    ];
    with_program(&code, |uc, state| {
        uc.reg_write(Reg::X19, 0x5555).unwrap();
        let mut memory = Arm64GuestMemory { uc, run: Some(state) };
        assert_eq!(memory.call_guest_full(CODE, &[]), Some(u64::from(DOWN | DIVISION)));
        // The other registers are the caller's again.
        assert_eq!((uc.reg_read(Reg::SP).unwrap(), uc.reg_read(Reg::X19).unwrap()), (TOP, 0x5555));
    });
}

#[test]
fn a_new_thread_starts_with_neither_its_maker_s_rounding_nor_its_flags() {
    with_program(&[0xD65F_03C0], |uc, state| {
        uc.reg_write(Reg::FPCR, u64::from(DOWN)).unwrap();
        uc.reg_write(Reg::FPSR, u64::from(INEXACT)).unwrap();
        let mut memory = Arm64GuestMemory { uc, run: Some(state) };
        let id = memory.create_thread(CODE as u32, 0, 0).unwrap();
        let theirs = memory.thread_registers(id).unwrap();
        assert_eq!((theirs.fpcr, theirs.fpsr), (0, 0));
        // The maker keeps its own.
        let own = memory.full_registers().unwrap();
        assert_eq!((own.fpcr, own.fpsr), (DOWN, INEXACT));
    });
}
