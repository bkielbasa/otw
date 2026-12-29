//! A callback of the system's that faults and is ended with 0 (#2625),
//! run by the Unicorn runner alone and with the interpreter before it, as
//! 32-bit and as 64-bit code: the call that made it returns to the program
//! with the program's registers, and can be made again.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::interpret::Interpreter;
use super::*;
use crate::memory::{ApiOutcome, GuestMemoryAt};
use crate::pe::ImportName;
use crate::syscall::Args;

const CODE: u64 = 0x0040_0000;
const CALLBACK: u32 = CODE as u32 + 0x1000;
const STACK: u64 = 0x0050_0000;
/// The imports: the dispatcher, a call that calls [`CALLBACK`] guarded, and
/// the callback's frame handler (32-bit).
const DISPATCHER: u32 = THUNK_BASE;
const CALL: u32 = THUNK_BASE + crate::iat::THUNK_STRIDE;
const HANDLER: u32 = THUNK_BASE + 2 * crate::iat::THUNK_STRIDE;

struct Calls {
    /// The stack pointer of the call being made.
    level: std::cell::Cell<u64>,
    /// The flags of each record the handler saw.
    seen: Rc<RefCell<Vec<u32>>>,
}

impl SystemCalls for Calls {
    fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
        Some(0)
    }

    fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, _caller: u32) -> Option<ApiOutcome> {
        match name.as_str()? {
            // (seh64's guard, by hand: the frame round the callback is
            // known by the callback's level.)
            "OTW_DispatchException64" => {
                assert_eq!(memory.callback_levels().last(), Some(&self.level.get()));
                let context = memory.read_bytes_at(args.wide(1), crate::context64::CONTEXT_SIZE as usize)?;
                let mut full = crate::context64::decode(&context);
                assert_eq!(memory.read_u64_at(full.gpr[4]), Some(SENTINEL_BASE.into()), "the callback's return address");
                (full.rip, full.gpr[0]) = (SENTINEL_BASE.into(), 0);
                full.gpr[4] += 8;
                memory.request_resume_full(full);
                Some(ApiOutcome::wide(0, 0))
            }
            "Handler" => {
                let esp = memory.registers()?.esp;
                let record = memory.read_u32(esp + 4)?;
                self.seen.borrow_mut().push(memory.read_u32(record + 4)?);
                Some(ApiOutcome::new(crate::eh::CONTINUE_SEARCH, 0))
            }
            _ if memory.ptr_size() == 8 => {
                self.level.set(memory.full_registers()?.gpr[4]);
                Some(ApiOutcome::wide(memory.call_guest_wide(CALLBACK, &[1, 2, 3, 4]).unwrap_or(9), 0))
            }
            _ => Some(ApiOutcome::new(crate::eh::call_guarded(memory, CALLBACK, &[1, 2, 3, 4]).unwrap_or(9) as u32, 0)),
        }
    }
}

/// What the program returned, and the flags its handler saw.
fn run(x64: bool, interpret: bool) -> (Option<u64>, Vec<u32>) {
    let process = ProcessShared::new(false);
    let mut uc = thread_cpu(x64).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    state.borrow_mut().x64 = x64;
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x2000).unwrap();
    map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
    map_in(&mut uc, &state, THUNK_BASE as u64, 0x1000).unwrap();
    uc.mem_write(THUNK_BASE as u64, &crate::thunk::Width::of(x64, false).page()).unwrap();
    // mov ebx, 0x1000; mov eax, CALL; call eax; mov esi, eax;
    // mov eax, CALL; call eax; add eax, esi; add eax, ebx; add eax, 0x70; ret
    let mov_eax = [&[0xB8][..], &CALL.to_le_bytes()].concat();
    let code = [&[0xBB, 0, 0x10, 0, 0][..], &mov_eax, &[0xFF, 0xD0, 0x89, 0xC6], &mov_eax, &[0xFF, 0xD0, 0x01, 0xF0, 0x01, 0xD8, 0x83, 0xC0, 0x70, 0xC3]].concat();
    uc.mem_write(CODE, &code).unwrap();
    let tib = TIB_BASE.to_le_bytes();
    let mut callback = Vec::new();
    if !x64 {
        // push HANDLER; push [tib]; mov [tib], esp
        callback = [&[0x68][..], &HANDLER.to_le_bytes(), &[0xFF, 0x35], &tib, &[0x89, 0x25], &tib].concat();
        let block: Vec<u8> = [u32::MAX, STACK as u32 + 0x1_0000, STACK as u32].iter().flat_map(|w| w.to_le_bytes()).collect();
        map_in(&mut uc, &state, u64::from(TIB_BASE), 0x1000).unwrap();
        uc.mem_write(u64::from(TIB_BASE), &block).unwrap();
    }
    // xor ebx, ebx; mov eax, [ebx]: a read of address 0
    callback.extend([0x31, 0xDB, 0x8B, 0x03, 0xC3]);
    uc.mem_write(CALLBACK.into(), &callback).unwrap();
    let entry = |name: &str, thunk_va| {
        let dll = if thunk_va == DISPATCHER { KERNEL_DLL } else { "KERNEL32.dll" };
        iat::IatEntry { dll: dll.into(), name: ImportName::ByName(name.into()), slot_va: 0, thunk_va }
    };
    let iat = iat::Iat::from_entries(vec![entry(EXCEPTION_DISPATCHER, DISPATCHER), entry("Call", CALL), entry("Handler", HANDLER)]);
    state.borrow_mut().dispatcher = DISPATCHER;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let calls: Rc<dyn SystemCalls> = Rc::new(Calls { level: Default::default(), seen: seen.clone() });
    state.borrow_mut().subsystem = Some(calls.clone());
    install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
    let interpreter = interpret.then(|| Rc::new(Interpreter::new(vec![(u64::from(THUNK_BASE), u64::from(THUNK_BASE) + 0x1000)], 0)));
    state.borrow_mut().interpreter = interpreter;
    uc.reg_write(if x64 { Reg::RSP } else { Reg::ESP }, STACK + 0x8000).unwrap();
    let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
    let result = memory.call_guest_full(CODE, &[], None, None);
    if !x64 {
        assert_eq!(memory.read_u32(TIB_BASE), Some(u32::MAX), "the chain as before");
    }
    process.space.detach(cursor);
    assert_eq!((&state.borrow().error, state.borrow().exit_code), (&None, None));
    let seen = seen.borrow().clone();
    (result, seen)
}

#[test]
fn a_fault_in_a_guarded_callback_ends_it_with_0_and_the_program_goes_on() {
    for interpret in [false, true] {
        // The handler: asked, then unwound, for each of the two calls.
        let (asked, unwound) = (0, crate::eh::EH_UNWINDING);
        assert_eq!(run(false, interpret), (Some(0x1070), vec![asked, unwound, asked, unwound]), "32-bit, interpreter {interpret}");
        assert_eq!(run(true, interpret), (Some(0x1070), vec![]), "64-bit, interpreter {interpret}");
    }
}
