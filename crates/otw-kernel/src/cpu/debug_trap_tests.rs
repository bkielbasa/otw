//! F1 and `ud2` (`ud1`, `ud0`) in a 32-bit and a 64-bit program, with a
//! handler, on Unicorn alone and with the interpreter before it: what the
//! handler sees is what Windows gives one (hang2300.c `raise`, run
//! 51865890983; trap2301.c, run 52408664081, #2617).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::interpret::Interpreter;
use super::*;
use crate::eh::Vectored;
use crate::memory::{ApiOutcome, GuestMemoryAt, USER_EFLAGS_64};
use crate::pe::ImportName;
use crate::syscall::Args;

const CODE: u64 = 0x0040_0000;
/// The 32-bit program's vectored handler, and its data: where its next
/// note goes, and after it ("SET" below) the EFlags bits to set at the
/// first exception.
const HANDLER: u64 = CODE + 0x100;
const NEXT: u64 = CODE + 0x800;
const NOTES: u64 = CODE + 0x900;
const STACK: u64 = 0x0050_0000;
const TF: u32 = memory::EFLAGS_TF;
const RF: u32 = crate::debugregs::EFLAGS_RF as u32;
const ILLEGAL: u32 = 0xC000_001D;

/// `int1; nop; nop; mov eax, 0x77; ret`.
const TRAPS: [u8; 9] = [0xF1, 0x90, 0x90, 0xB8, 0x77, 0, 0, 0, 0xC3];

/// Notes the record's code, flags, address and parameter count, the
/// context's Eip and EFlags; advances Eip by `[NEXT + 8]` on an illegal
/// instruction; sets the bits at SET (`NEXT + 4`) in the context's
/// EFlags, once; goes on (EXCEPTION_CONTINUE_EXECUTION).
const NOTING: [u8; 116] = [
    0x56, 0x57, // push esi; push edi
    0x8B, 0x44, 0x24, 0x0C, // mov eax, [esp+12] (EXCEPTION_POINTERS)
    0x8B, 0x30, // mov esi, [eax] (the record)
    0x8B, 0x50, 0x04, // mov edx, [eax+4] (the context)
    0x8B, 0x3D, 0x00, 0x08, 0x40, 0x00, // mov edi, [NEXT]
    0x8B, 0x0E, 0x89, 0x0F, // mov ecx, [esi]; mov [edi], ecx
    0x8B, 0x4E, 0x04, 0x89, 0x4F, 0x04, // ... [esi+4] to [edi+4]
    0x8B, 0x4E, 0x0C, 0x89, 0x4F, 0x08, // ... [esi+12] to [edi+8]
    0x8B, 0x4E, 0x10, 0x89, 0x4F, 0x0C, // ... [esi+16] to [edi+12]
    0x8B, 0x8A, 0xB8, 0, 0, 0, 0x89, 0x4F, 0x10, // ... [edx+0xB8] to [edi+16]
    0x8B, 0x8A, 0xC0, 0, 0, 0, 0x89, 0x4F, 0x14, // ... [edx+0xC0] to [edi+20]
    0x83, 0x05, 0x00, 0x08, 0x40, 0x00, 0x18, // add dword [NEXT], 24
    0x81, 0x3E, 0x1D, 0x00, 0x00, 0xC0, // cmp dword [esi], 0xC000001D
    0x75, 0x0C, // jne +12
    0x8B, 0x0D, 0x08, 0x08, 0x40, 0x00, // mov ecx, [SKIP]
    0x01, 0x8A, 0xB8, 0, 0, 0, // add [edx+0xB8], ecx
    0x8B, 0x0D, 0x04, 0x08, 0x40, 0x00, // mov ecx, [SET]
    0x09, 0x8A, 0xC0, 0, 0, 0, // or [edx+0xC0], ecx
    0xC7, 0x05, 0x04, 0x08, 0x40, 0x00, 0, 0, 0, 0, // mov dword [SET], 0
    0x5F, 0x5E, // pop edi; pop esi
    0xB8, 0xFF, 0xFF, 0xFF, 0xFF, // mov eax, -1
    0xC2, 0x04, 0x00, // ret 4
];

/// An exception as the handler saw it: code, flags, the address and the
/// context's program counter from [`CODE`], the parameters, whether the
/// context's trap flag was on.
type Seen = (u32, u32, i64, i64, u32, bool);

/// The subsystem: a 64-bit program's dispatcher (it goes on at the
/// context, advancing Rip by `skip` on an illegal instruction and setting
/// the trap flag once if asked), a 32-bit one's handler.
struct Calls {
    seen: Rc<RefCell<Vec<Seen>>>,
    rfs: Rc<RefCell<Vec<bool>>>,
    step: std::cell::Cell<bool>,
    skip: u64,
}

impl SystemCalls for Calls {
    fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
        None
    }

    fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, _caller: u32) -> Option<ApiOutcome> {
        if name.as_str()? != "OTW_DispatchException64" {
            return None;
        }
        let (record, context) = (args.wide(0), args.wide(1));
        let (code, flags) = (memory.read_u32_at(record)?, memory.read_u32_at(record + 4)?);
        let (address, params) = (memory.read_ptr_at(record + 0x10)?, memory.read_u32_at(record + 0x18)?);
        let mut full = crate::context64::decode(&memory.read_bytes_at(context, crate::context64::CONTEXT_SIZE as usize)?);
        self.seen.borrow_mut().push((code, flags, address as i64 - CODE as i64, full.rip as i64 - CODE as i64, params, full.eflags as u32 & TF != 0));
        self.rfs.borrow_mut().push(full.eflags as u32 & RF != 0);
        if code == ILLEGAL {
            full.rip = full.rip.wrapping_add(self.skip);
        }
        if self.step.take() {
            full.eflags |= u64::from(TF);
        }
        memory.request_resume_full(full);
        Some(ApiOutcome::wide(0, 0))
    }

    fn exception_handlers(&self) -> Vectored {
        Vectored { exception: vec![HANDLER], ..Vectored::default() }
    }
}

/// Runs `code` at [`CODE`], its handler setting the trap flag at the first
/// exception if `step`: what it returned, the exceptions its handler
/// saw, and the run's error.
fn run(code: &[u8], x64: bool, step: bool, interpret: bool) -> (Option<u64>, Vec<Seen>, Option<String>) {
    run_at(code, 0, 0, x64, step, interpret).0
}

fn run_at(code: &[u8], offset: u64, skip: u32, x64: bool, step: bool, interpret: bool) -> ((Option<u64>, Vec<Seen>, Option<String>), Vec<bool>) {
    let process = ProcessShared::new(false);
    let mut uc = thread_cpu(x64).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    state.borrow_mut().x64 = x64;
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
    map_in(&mut uc, &state, THUNK_BASE as u64, 0x1000).unwrap();
    uc.mem_write(THUNK_BASE as u64, &crate::thunk::Width::of(x64, false).page()).unwrap();
    uc.mem_write(CODE + offset, code).unwrap();
    if offset != 0 {
        uc.mem_write(CODE, &[0xB8, 0x77, 0, 0, 0, 0xC3]).unwrap();
    }
    let words = |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
    if !x64 {
        uc.mem_write(HANDLER, &NOTING).unwrap();
        uc.mem_write(NEXT, &words(&[NOTES as u32, if step { TF } else { 0 }, skip])).unwrap();
        // The thread's block: no frame handlers, the stack's bounds.
        map_in(&mut uc, &state, u64::from(TIB_BASE), 0x1000).unwrap();
        uc.mem_write(u64::from(TIB_BASE), &words(&[u32::MAX, STACK as u32 + 0x1_0000, STACK as u32])).unwrap();
    }
    let entry = iat::IatEntry { dll: KERNEL_DLL.into(), name: ImportName::ByName(EXCEPTION_DISPATCHER.into()), slot_va: 0, thunk_va: THUNK_BASE };
    let iat = iat::Iat::from_entries(vec![entry]);
    state.borrow_mut().dispatcher = THUNK_BASE;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let rfs = Rc::new(RefCell::new(Vec::new()));
    let calls: Rc<dyn SystemCalls> = Rc::new(Calls { seen: seen.clone(), rfs: rfs.clone(), step: std::cell::Cell::new(step), skip: skip as i32 as i64 as u64 });
    state.borrow_mut().subsystem = Some(calls.clone());
    install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
    let interpreter = interpret.then(|| Rc::new(Interpreter::new(vec![(u64::from(THUNK_BASE), u64::from(THUNK_BASE) + 0x1000)], 0)));
    state.borrow_mut().interpreter = interpreter;
    uc.reg_write(if x64 { Reg::RSP } else { Reg::ESP }, STACK + 0x8000).unwrap();
    let result = UnicornGuestMemory { uc: &mut uc, run: Some(&state) }.call_guest_full(CODE + offset, &[], None, None);
    if !x64 {
        let word = |at: u64| u32::from_le_bytes(uc.mem_read_as_vec(at, 4).unwrap().try_into().unwrap());
        for at in (NOTES..u64::from(word(NEXT))).step_by(24) {
            let from = |value: u32| i64::from(value) - CODE as i64;
            seen.borrow_mut().push((word(at), word(at + 4), from(word(at + 8)), from(word(at + 16)), word(at + 12), word(at + 20) & TF != 0));
            rfs.borrow_mut().push(word(at + 20) & RF != 0);
        }
    }
    process.space.detach(cursor);
    let error = state.borrow().error.clone();
    let seen = seen.borrow().clone();
    let rfs = rfs.borrow().clone();
    ((result, seen, error), rfs)
}

/// Every CPU a hosted program can have: 32-bit and 64-bit, on Unicorn
/// alone and with the interpreter.
const CPUS: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

#[test]
fn f1_is_one_single_step_at_the_instruction_after_it() {
    assert_ne!(USER_EFLAGS_64 & TF, 0);
    for (x64, interpret) in CPUS {
        let (result, seen, error) = run(&TRAPS, x64, false, interpret);
        assert_eq!(error, None, "x64 {x64}, interpreter {interpret}");
        assert_eq!(seen, [(STATUS_SINGLE_STEP, 0, 1, 1, 0, false)], "x64 {x64}, interpreter {interpret}");
        assert_eq!(result, Some(0x77), "the program goes on after it: x64 {x64}, interpreter {interpret}");
    }
}

#[test]
fn a_handler_that_sets_the_trap_flag_after_f1_gets_the_next_step() {
    for (x64, interpret) in CPUS {
        let (result, seen, error) = run(&TRAPS, x64, true, interpret);
        assert_eq!(error, None, "x64 {x64}, interpreter {interpret}");
        assert_eq!(seen, [(STATUS_SINGLE_STEP, 0, 1, 1, 0, false), (STATUS_SINGLE_STEP, 0, 2, 2, 0, false)], "x64 {x64}, interpreter {interpret}");
        assert_eq!(result, Some(0x77));
    }
}

#[test]
fn each_f1_of_several_is_raised() {
    // int1; int1; mov eax, 0x77; ret
    let code = [0xF1, 0xF1, 0xB8, 0x77, 0, 0, 0, 0xC3];
    for (x64, interpret) in CPUS {
        let (result, seen, error) = run(&code, x64, false, interpret);
        assert_eq!((error, result), (None, Some(0x77)));
        assert_eq!(seen.iter().map(|s| (s.0, s.2, s.3)).collect::<Vec<_>>(), [(STATUS_SINGLE_STEP, 1, 1), (STATUS_SINGLE_STEP, 2, 2)]);
    }
}

#[test]
fn ud2_is_an_illegal_instruction_at_the_instruction() {
    // ud2; nop; mov eax, 0x77; ret (#2617).
    let code = [0x0F, 0x0B, 0x90, 0xB8, 0x77, 0, 0, 0, 0xC3];
    for (x64, interpret) in CPUS {
        let ((result, seen, error), rfs) = run_at(&code, 0, 2, x64, false, interpret);
        assert_eq!(error, None, "x64 {x64}, interpreter {interpret}");
        assert_eq!(seen, [(ILLEGAL, 0, 0, 0, 0, false)], "x64 {x64}, interpreter {interpret}");
        assert_eq!(rfs, [true], "fault sets RF: x64 {x64}, interpreter {interpret}");
        assert_eq!(result, Some(0x77), "x64 {x64}, interpreter {interpret}");
    }
}

#[test]
fn a_handler_that_sets_the_trap_flag_after_ud2_steps_the_next_instruction() {
    // ud2; nop; nop; mov eax, 0x77; ret (rtl1445.c `r3_step_ud2`).
    let code = [0x0F, 0x0B, 0x90, 0x90, 0xB8, 0x77, 0, 0, 0, 0xC3];
    for (x64, interpret) in CPUS {
        let ((result, seen, error), rfs) = run_at(&code, 0, 2, x64, true, interpret);
        assert_eq!(error, None, "x64 {x64}, interpreter {interpret}");
        assert_eq!(
            seen,
            [(ILLEGAL, 0, 0, 0, 0, false), (STATUS_SINGLE_STEP, 0, 3, 3, 0, false)],
            "x64 {x64}, interpreter {interpret}"
        );
        assert_eq!(rfs, [true, false], "x64 {x64}, interpreter {interpret}");
        assert_eq!(result, Some(0x77));
    }
}

#[test]
fn prefixed_ud2_and_ud1_and_ud0_are_illegal_instructions_at_their_start() {
    let tail = [0xB8, 0x77, 0, 0, 0, 0xC3];
    for (x64, interpret) in CPUS {
        let mut forms: Vec<&[u8]> = vec![&[0x66, 0x0F, 0x0B], &[0xF3, 0x0F, 0x0B], &[0x0F, 0xB9, 0xC0], &[0x0F, 0xFF, 0xC0]];
        if x64 {
            forms.push(&[0x48, 0x0F, 0x0B]);
        }
        for ud in forms {
            let code = [ud, &tail[..]].concat();
            let ((result, seen, error), rfs) = run_at(&code, 0, ud.len() as u32, x64, false, interpret);
            assert_eq!((error, result), (None, Some(0x77)), "{ud:02x?}, x64 {x64}, interpreter {interpret}");
            assert_eq!(seen, [(ILLEGAL, 0, 0, 0, 0, false)], "{ud:02x?}, x64 {x64}, interpreter {interpret}");
            assert_eq!(rfs, [true]);
        }
    }
}

#[test]
fn ud2_at_the_end_of_the_last_mapped_page_is_raised() {
    // CODE + 0x1000 is unmapped (`trap2301.c` `last`); the handler jumps
    // back to `CODE` (`skip` = -0xFFE).
    for (x64, interpret) in CPUS {
        let ((result, seen, error), rfs) = run_at(&[0x0F, 0x0B], 0xFFE, (-0xFFEi32) as u32, x64, false, interpret);
        assert_eq!((error, result), (None, Some(0x77)), "x64 {x64}, interpreter {interpret}");
        assert_eq!(seen, [(ILLEGAL, 0, 0xFFE, 0xFFE, 0, false)], "x64 {x64}, interpreter {interpret}");
        assert_eq!(rfs, [true]);
    }
}

#[test]
fn undefined_opcode_distinguishes_ud_from_real_instructions() {
    assert!(undefined_opcode(&[0x0F, 0x0B], false));
    assert!(undefined_opcode(&[0x0F, 0xB9, 0xC0], false));
    assert!(undefined_opcode(&[0x0F, 0xFF, 0xC0], false));
    assert!(undefined_opcode(&[0x2E, 0x66, 0x67, 0xF0, 0xF2, 0xF3, 0x0F, 0x0B], false));
    assert!(undefined_opcode(&[0x48, 0x0F, 0x0B], true));
    assert!(!undefined_opcode(&[0x48, 0x0F, 0x0B], false), "0x48 is dec eax in 32-bit mode");
    let mut max_15 = vec![0x66; 13];
    max_15.extend([0x0F, 0x0B]);
    assert!(undefined_opcode(&max_15, true));
    let too_long_window = [vec![0x66; 14], vec![0x0F]].concat();
    assert!(!undefined_opcode(&too_long_window, true));
    // 3-byte 0F 38 / 0F 3A, VEX, EVEX, and truncated 0F are not UD2/UD1/UD0.
    for other in [
        &[0x0F, 0x38, 0x0B, 0xC1][..],
        &[0x66, 0x0F, 0x3A, 0x0B, 0xC1, 0x01],
        &[0xC5, 0xF8, 0x0B],
        &[0xC4, 0xE2, 0x79, 0x0B],
        &[0x62, 0xF1, 0x7C, 0x48, 0x0B],
        &[0x0F],
        &[],
    ] {
        assert!(!undefined_opcode(other, true), "{other:02x?}");
        assert!(!undefined_opcode(other, false), "{other:02x?}");
    }
}

#[test]
fn another_invalid_instruction_is_not_taken_for_it() {
    // Real-CPU instructions the engine lacks (GFNI `gf2p8affineqb xmm0,
    // xmm0, 0`, AVX-512 `vaddps zmm0, zmm0, zmm0`) still end the run as
    // OTW's gap instead of being blamed on the program (#2617).
    let tail = [0xB8, 0x77, 0, 0, 0, 0xC3];
    for lacked in [&[0x66, 0x0F, 0x3A, 0xCE, 0xC0, 0x00][..], &[0x62, 0xF1, 0x7C, 0x48, 0x58, 0xC0]] {
        let code = [lacked, &tail[..]].concat();
        for x64 in [false, true] {
            if lacked[0] == 0x62 && !x64 {
                // (62 is `bound` in 32-bit mode.)
                continue;
            }
            let (result, seen, error) = run(&code, x64, false, false);
            assert_eq!((result, seen), (None, Vec::new()), "{lacked:02x?}, x64 {x64}: the run ends as before");
            assert!(error.as_deref().is_some_and(|e| e.contains("INSN_INVALID")), "{lacked:02x?}, x64 {x64}: {error:?}");
        }
    }
}
