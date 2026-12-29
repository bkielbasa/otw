//! The hosted runner asks the subsystem for an import's argument count
//! at the import's first call only (#2860): a program of a few
//! instructions, 32-bit and 64-bit, the asks counted.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::memory::ApiOutcome;
use crate::pe::ImportName;
use crate::syscall::Args;
use std::collections::BTreeMap;

const CODE: u64 = 0x0040_0000;
const STACK: u64 = 0x0050_0000;
/// The imports: the dispatcher, and two functions of no arguments.
const DISPATCHER: u32 = THUNK_BASE;
const FIRST: u32 = THUNK_BASE + crate::iat::THUNK_STRIDE;
const SECOND: u32 = THUNK_BASE + 2 * crate::iat::THUNK_STRIDE;

#[derive(Default)]
struct Calls {
    /// How often each function's count was asked for, and how often it
    /// was called.
    asked: RefCell<BTreeMap<String, usize>>,
    called: RefCell<BTreeMap<String, usize>>,
}

impl SystemCalls for Calls {
    fn arg_count(&self, _dll: &str, name: &ImportName) -> Option<usize> {
        *self.asked.borrow_mut().entry(name.as_str()?.into()).or_default() += 1;
        Some(0)
    }

    fn call(&self, _memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, _caller: u32) -> Option<ApiOutcome> {
        *self.called.borrow_mut().entry(name.as_str()?.into()).or_default() += 1;
        Some(if args.x64() { ApiOutcome::wide(1, 0) } else { ApiOutcome::new(1, 0) })
    }
}

/// A program that calls the first import `first` times and the second
/// `second` times: (asks, calls) by function.
fn run(x64: bool, first: usize, second: usize) -> (BTreeMap<String, usize>, BTreeMap<String, usize>) {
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
    // mov eax, thunk; call eax (each call); ret
    let call = |thunk: u32| [&[0xB8][..], &thunk.to_le_bytes(), &[0xFF, 0xD0]].concat();
    let mut code: Vec<u8> = Vec::new();
    for _ in 0..first {
        code.extend(call(FIRST));
    }
    for _ in 0..second {
        code.extend(call(SECOND));
    }
    code.push(0xC3);
    uc.mem_write(CODE, &code).unwrap();
    let entry = |name: &str, thunk_va| {
        let dll = if thunk_va == DISPATCHER { KERNEL_DLL } else { "KERNEL32.dll" };
        iat::IatEntry { dll: dll.into(), name: ImportName::ByName(name.into()), slot_va: 0, thunk_va }
    };
    let iat = iat::Iat::from_entries(vec![entry(EXCEPTION_DISPATCHER, DISPATCHER), entry("First", FIRST), entry("Second", SECOND)]);
    state.borrow_mut().dispatcher = DISPATCHER;
    let calls = Rc::new(Calls::default());
    let subsystem: Rc<dyn SystemCalls> = calls.clone();
    state.borrow_mut().subsystem = Some(subsystem.clone());
    install_hooks(&mut uc, &state, &iat, subsystem, THUNK_BASE + 0x1000).unwrap();
    uc.reg_write(if x64 { Reg::RSP } else { Reg::ESP }, STACK + 0x8000).unwrap();
    let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
    let result = memory.call_guest_full(CODE, &[], None, None);
    assert_eq!(result, Some(1), "the program ran to its end");
    process.space.detach(cursor);
    assert_eq!((&state.borrow().error, state.borrow().exit_code), (&None, None));
    let counts = (calls.asked.borrow().clone(), calls.called.borrow().clone());
    counts
}

fn by_name(first: usize, second: usize) -> BTreeMap<String, usize> {
    [("First".to_string(), first), ("Second".to_string(), second)].into_iter().filter(|(_, count)| *count != 0).collect()
}

#[test]
fn an_imports_argument_count_is_asked_at_its_first_call_only() {
    for x64 in [false, true] {
        assert_eq!(run(x64, 40, 3), (by_name(1, 1), by_name(40, 3)), "64-bit: {x64}");
        assert_eq!(run(x64, 1, 0), (by_name(1, 0), by_name(1, 0)), "64-bit: {x64}");
    }
}
