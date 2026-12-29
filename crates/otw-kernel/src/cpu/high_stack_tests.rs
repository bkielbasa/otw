//! Tests of a 64-bit program whose stack is above 4 GiB (#2059): API calls,
//! their stack arguments, callbacks and exception dispatch, with nothing
//! mapped at the stack's low 4 GiB alias.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::memory::{ApiOutcome, GuestMemoryAt};
use crate::pe::ImportName;
use crate::syscall::Args;

/// The 64-bit MSYS2 runtime's own stack is in 0x6_0000_0000..0x8_0000_0000;
/// this one is just past it, with its low half (0x8000) unmapped.
const STACK: u64 = 0x8_0000_0000;
const CODE: u64 = 0x0040_0000;
/// A callback the call makes: `mov rax, [rsp+0x28]; add rax, rcx; ret`
/// (its fifth argument plus its first).
const CALLBACK: u64 = CODE + 0x80;
const FAULTS: u64 = CODE + 0x100;
/// Past the faulting `mov rax, [0]` of [`FAULTS`].
const LANDING: u64 = FAULTS + 12;
const RESULT: u64 = 0x1234_5678_9ABC;

/// The program: six arguments to `Six` (two on the stack above the home
/// area), through its thunk, then back to whoever called it.
const MAIN: [u8; 56] = [
    0x48, 0x83, 0xEC, 0x38, // sub rsp, 0x38
    0x48, 0xC7, 0x44, 0x24, 0x20, 0x05, 0, 0, 0, // mov qword [rsp+0x20], 5
    0x48, 0xC7, 0x44, 0x24, 0x28, 0x06, 0, 0, 0, // mov qword [rsp+0x28], 6
    0xB9, 0x01, 0, 0, 0, // mov ecx, 1
    0xBA, 0x02, 0, 0, 0, // mov edx, 2
    0x41, 0xB8, 0x03, 0, 0, 0, // mov r8d, 3
    0x41, 0xB9, 0x04, 0, 0, 0, // mov r9d, 4
    0xB8, 0x00, 0x00, 0x00, 0x70, // mov eax, THUNK_BASE
    0xFF, 0xD0, // call rax
    0x48, 0x83, 0xC4, 0x38, // add rsp, 0x38
    0xC3, // ret
];
/// Where `Six` returns to.
const AFTER_CALL: u64 = CODE + 51;

/// Faults reading 0; its handler resumes at [`LANDING`], which returns 0x77.
const FAULTING: [u8; 22] = [
    0x48, 0x83, 0xEC, 0x28, // sub rsp, 0x28
    0x48, 0x8B, 0x04, 0x25, 0, 0, 0, 0, // mov rax, [0]
    0x48, 0x83, 0xC4, 0x28, // add rsp, 0x28
    0xB8, 0x77, 0, 0, 0, // mov eax, 0x77
    0xC3, // ret
];

#[derive(Default)]
struct Seen {
    args: Vec<u64>,
    caller: u32,
    callback: Option<u64>,
    /// The dispatcher's record and context, the exception code, and the
    /// context's RSP.
    dispatch: Option<(u64, u64, u32, u64)>,
}

/// `Six` (six arguments), which calls [`CALLBACK`] and returns
/// [`RESULT`]; and the 64-bit exception dispatcher, which resumes at
/// [`LANDING`] with the faulting frame's stack pointer.
struct Calls(Rc<RefCell<Seen>>);

impl SystemCalls for Calls {
    fn arg_count(&self, _dll: &str, name: &ImportName) -> Option<usize> {
        (name.as_str() == Some("Six")).then_some(6)
    }

    fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, caller: u32) -> Option<ApiOutcome> {
        match name.as_str()? {
            "Six" => {
                let callback = memory.call_guest_at(CALLBACK, &[10, 20, 30, 40, 50]);
                let mut seen = self.0.borrow_mut();
                seen.args = args.all_wide().to_vec();
                seen.caller = caller;
                seen.callback = callback;
                Some(ApiOutcome::wide(RESULT, 0))
            }
            "OTW_DispatchException64" => {
                let (record, context) = (args.wide(0), args.wide(1));
                let code = memory.read_u32_at(record)?;
                let rsp = memory.read_ptr_at(context + u64::from(crate::context64::RSP))?;
                self.0.borrow_mut().dispatch = Some((record, context, code, rsp));
                let mut full = memory.full_registers()?;
                full.rip = LANDING;
                full.gpr[4] = rsp;
                memory.request_resume_full(full);
                Some(ApiOutcome::wide(0, 0))
            }
            _ => None,
        }
    }
}

/// A 64-bit CPU with the hooks of a process whose imports are `Six` and
/// the exception dispatcher, its stack mapped at [`STACK`] only.
fn high_stack_cpu(seen: &Rc<RefCell<Seen>>) -> (Arc<ProcessShared>, Unicorn<'static, ()>, Rc<RefCell<RunState<'static>>>, Cursor) {
    let process = ProcessShared::new(false);
    let mut uc = thread_cpu(true).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    state.borrow_mut().x64 = true;
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
    map_in(&mut uc, &state, THUNK_BASE as u64, 0x1000).unwrap();
    uc.mem_write(THUNK_BASE as u64, &crate::thunk::Width::X64.page()).unwrap();
    uc.mem_write(CODE, &MAIN).unwrap();
    uc.mem_write(CALLBACK, &[0x48, 0x8B, 0x44, 0x24, 0x28, 0x48, 0x01, 0xC8, 0xC3]).unwrap();
    uc.mem_write(FAULTS, &FAULTING).unwrap();
    let entry = |dll: &str, name: &str, thunk_va: u32| iat::IatEntry { dll: dll.into(), name: ImportName::ByName(name.into()), slot_va: 0, thunk_va };
    let iat = iat::Iat::from_entries(vec![entry("TEST.dll", "Six", THUNK_BASE), entry(KERNEL_DLL, EXCEPTION_DISPATCHER, THUNK_BASE + iat::THUNK_STRIDE)]);
    state.borrow_mut().dispatcher = THUNK_BASE + iat::THUNK_STRIDE;
    let calls: Rc<dyn SystemCalls> = Rc::new(Calls(seen.clone()));
    install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
    uc.reg_write(Reg::RSP, STACK + 0x8000).unwrap();
    (process, uc, state, cursor)
}

#[test]
fn an_api_call_on_a_stack_above_4_gib_returns_to_its_caller_with_its_stack_arguments() {
    // #2059: the hook read ESP and a dword return address; with RSP at
    // 0x8_0000_7FC8 it read the unmapped low alias (or another stack's)
    // and the call "returned" to 0.
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (process, mut uc, state, cursor) = high_stack_cpu(&seen);
    uc.reg_write(Reg::RBX, 0x5555).unwrap();
    let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
    let result = memory.call_guest_full(CODE, &[], None, None);
    assert_eq!(state.borrow().error, None);
    assert_eq!(result, Some(RESULT), "back in the program after the call, its result in RAX");
    let seen = seen.borrow();
    assert_eq!(seen.args, [1, 2, 3, 4, 5, 6], "the fifth and sixth from above the home area, on the high stack");
    assert_eq!(seen.caller, AFTER_CALL as u32);
    assert_eq!(seen.callback, Some(50 + 10), "a callback made from the call, on the high stack, came back");
    assert_eq!((uc.reg_read(Reg::RSP).unwrap(), uc.reg_read(Reg::RBX).unwrap()), (STACK + 0x8000, 0x5555));
    assert!(state.borrow().levels.is_empty());
    process.space.detach(cursor);
}

#[test]
fn a_fault_on_a_stack_above_4_gib_is_dispatched_there_and_resumed() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (process, mut uc, state, cursor) = high_stack_cpu(&seen);
    let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
    let result = memory.call_guest_full(FAULTS, &[], None, None);
    assert_eq!(state.borrow().error, None);
    assert_eq!(result, Some(0x77), "resumed past the fault, on its own level");
    let (record, context, code, rsp) = seen.borrow().dispatch.expect("dispatched");
    assert_eq!(code, crate::eh::STATUS_ACCESS_VIOLATION);
    // The faulting frame's RSP whole: the callback's frame, less 0x28.
    let frame = call_frame64(STACK + 0x8000, 0) - 0x28;
    assert_eq!(rsp, frame);
    assert!((STACK..frame).contains(&record) && (STACK..frame).contains(&context), "{record:#x} {context:#x} below {frame:#x}");
    assert!(state.borrow().resume.is_none() && state.borrow().levels.is_empty());
    process.space.detach(cursor);
}

#[test]
fn stack_slots_and_frames_keep_the_stack_pointers_high_half() {
    // The thunk hook's arguments: a 64-bit program's above the home area,
    // whole; a 32-bit one's as before.
    let sp = 0x8_0000_7FC8;
    assert_eq!(api_stack_pointer(sp, true), sp);
    assert_eq!(api_stack_pointer(0xFFFF_FFFF_0012_FF00, false), 0x0012_FF00);
    assert_eq!(stack_arg_address(sp, true, 4), sp + 0x28);
    assert_eq!(stack_arg_address(sp, true, 5), sp + 0x30);
    assert_eq!(stack_arg_address(0x0012_FF00, false, 0), 0x0012_FF04);
    assert_eq!(stack_arg_address(0xFFFF_FFF8, false, 1), 0x0, "a 32-bit stack wraps in its 4 GiB");
    // A callback's frame: below the caller's, 8 off 16-byte alignment.
    let frame = call_frame64(0x8_0000_8000, 6);
    assert_eq!(frame, 0x8_0000_7F38);
    assert_eq!(frame % 16, 8);
    assert_eq!(call_frame64(0x8_0000_8000, 0), 0x8_0000_7F48);
    // A fault's frame, below the faulting RSP.
    let fault = Fault { code: crate::eh::STATUS_ACCESS_VIOLATION, pc: CODE, address: CODE, params: [0, 0], param_count: 2 };
    let frame = fault_frame64(&fault, memory::FullRegisters { gpr: { let mut gpr = [0; 16]; gpr[4] = 0x8_0000_7000; gpr }, ..Default::default() });
    assert!(frame.base >> 32 == 8 && frame.record > frame.base && frame.context > frame.record && frame.context < 0x8_0000_7000);
}

#[test]
fn a_resume_is_placed_by_its_whole_stack_pointer() {
    // A resume at 0x8_0000_7000 below a callback level at 0x8_0000_8000
    // is that level's: by the low halves (0x7000 against 0x8000) it was
    // too, but one at 0x7_0001_0000 is not, and by its low half (0x1_0000)
    // it seemed to be.
    let mut state = RunState::new(ProcessShared::new(false));
    state.x64 = true;
    state.levels.push(0x8_0000_8000);
    let resume = memory::Resume { eip: LANDING as u32, esp: 0x7000, ebp: 0, regs: None, eflags: None };
    let full = |rsp: u64| memory::FullRegisters { gpr: { let mut gpr = [0; 16]; gpr[4] = rsp; gpr }, ..Default::default() };
    state.resume_full = Some(full(0x8_0000_7000));
    assert!(resume_belongs_here(&state, &resume));
    state.resume_full = Some(full(0x9_0000_7000));
    assert!(!resume_belongs_here(&state, &resume), "above the level: an outer one's");
    // A 32-bit one by its ESP.
    state.x64 = false;
    state.levels = vec![0x0012_0000];
    let low = memory::Resume { esp: 0x0011_F000, ..resume };
    assert!(resume_belongs_here(&state, &low));
}
