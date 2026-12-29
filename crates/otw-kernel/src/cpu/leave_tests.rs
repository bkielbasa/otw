//! A thread marked to end while it is inside callbacks (#2655), run by the
//! Unicorn runner alone and with the interpreter before it, as 32-bit and as
//! 64-bit code: it leaves them one after the other, none of the program's
//! code running on, and ends at its top level.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::interpret::Interpreter;
use super::*;
use crate::memory::ApiOutcome;
use crate::pe::ImportName;
use crate::syscall::Args;
use crate::terminate::{self, Ends};

const CODE: u64 = 0x0040_0000;
/// What the outer call calls, and what the inner one does.
const OUTER_CALLBACK: u32 = CODE as u32 + 0x100;
const INNER_CALLBACK: u32 = CODE as u32 + 0x200;
const STACK: u64 = 0x0050_0000;
const TOP: u64 = STACK + 0x8000;
const OUTER: u32 = THUNK_BASE;
const INNER: u32 = THUNK_BASE + crate::iat::THUNK_STRIDE;
const LEAVE: u32 = THUNK_BASE + 2 * crate::iat::THUNK_STRIDE;

type Seen = Rc<RefCell<Vec<(String, Option<u64>)>>>;

struct Calls {
    /// What each call got from its callback.
    seen: Seen,
}

impl SystemCalls for Calls {
    fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
        Some(0)
    }

    fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, _args: &Args, _caller: u32) -> Option<ApiOutcome> {
        let name = name.as_str()?;
        let callback = match name {
            "Outer" => OUTER_CALLBACK,
            "Inner" => INNER_CALLBACK,
            _ => {
                terminate::mark(memory.current_thread(), 4);
                return Some(ApiOutcome::new(0, 0));
            }
        };
        let answer = memory.call_guest_wide(callback, &[]);
        self.seen.borrow_mut().push((name.into(), answer));
        // (Whatever else the call would have called back.)
        assert_eq!(memory.call_guest_wide(callback, &[]), None);
        Some(ApiOutcome::new(0, 0))
    }
}

/// Runs a program two callbacks deep, thread `id` marked there: by a call
/// of its own, or in its own code (`spins`), as by another thread.
fn run(id: u32, x64: bool, interpret: bool, worker: bool, spins: bool) {
    let process = ProcessShared::new(false);
    let mut uc = thread_cpu(x64).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    {
        let mut state = state.borrow_mut();
        (state.x64, state.worker, state.running) = (x64, worker, vec![id]);
    }
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
    map_in(&mut uc, &state, THUNK_BASE as u64, 0x1000).unwrap();
    uc.mem_write(THUNK_BASE as u64, &crate::thunk::Width::of(x64, false).page()).unwrap();
    // mov eax, THUNK; call eax; mov eax, STACK; mov [eax], eax; ret
    for (at, thunk) in [(CODE, OUTER), (OUTER_CALLBACK.into(), INNER), (INNER_CALLBACK.into(), LEAVE)] {
        let code = [&[0xB8][..], &thunk.to_le_bytes(), &[0xFF, 0xD0, 0xB8], &(STACK as u32).to_le_bytes(), &[0x89, 0x00, 0xC3]].concat();
        uc.mem_write(at, &code).unwrap();
    }
    if spins {
        // jmp $
        uc.mem_write(INNER_CALLBACK.into(), &[0xEB, 0xFE]).unwrap();
        uc.add_code_hook(INNER_CALLBACK.into(), INNER_CALLBACK.into(), move |uc, _, _| {
            terminate::mark(id, 4);
            let _ = uc.emu_stop();
        })
        .unwrap();
    }
    let entry = |name: &str, thunk_va| iat::IatEntry { dll: "KERNEL32.dll".into(), name: ImportName::ByName(name.into()), slot_va: 0, thunk_va };
    let iat = iat::Iat::from_entries(vec![entry("Outer", OUTER), entry("Inner", INNER), entry("Leave", LEAVE)]);
    let seen = Seen::default();
    let calls: Rc<dyn SystemCalls> = Rc::new(Calls { seen: seen.clone() });
    state.borrow_mut().subsystem = Some(calls.clone());
    install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
    let interpreter = interpret.then(|| Rc::new(Interpreter::new(vec![(u64::from(THUNK_BASE), u64::from(THUNK_BASE) + 0x1000)], 0)));
    state.borrow_mut().interpreter = interpreter;
    let sp = if x64 { Reg::RSP } else { Reg::ESP };
    uc.reg_write(sp, TOP).unwrap();

    // (The program itself is the outermost level here.)
    let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
    assert_eq!(memory.call_guest_full(CODE, &[], None, None), None);
    assert_eq!(memory.read_u32(STACK as u32), Some(0), "none of its code ran on");
    assert_eq!(*seen.borrow(), [("Inner".to_string(), None), ("Outer".to_string(), None)]);
    assert_eq!(uc.reg_read(sp).unwrap(), TOP);
    {
        let state = state.borrow();
        assert!(state.levels.is_empty() && state.callback_depth == 0 && state.resume.is_none());
        assert!(state.error.is_none() && state.exit_code.is_none() && state.thread_signal.is_none());
        let ends = if worker { Ends::Thread(4) } else { Ends::First(4) };
        assert_eq!(terminated_here(&state), Some(ends), "out of its callbacks it ends");
    }
    assert!(end_terminated(&mut uc, &state));
    if worker {
        assert!(matches!(state.borrow().thread_signal, Some(ThreadSignal::Exit(4))));
    } else {
        assert_eq!(state.borrow().exit_code, Some(4));
    }
    terminate::forget(id);
    process.space.detach(cursor);
}

#[test]
fn a_thread_marked_in_a_callback_leaves_all_of_them_and_ends() {
    let mut id = 0x2655_8000;
    for x64 in [false, true] {
        for interpret in [false, true] {
            for worker in [false, true] {
                id += 4;
                run(id, x64, interpret, worker, false);
            }
        }
    }
}

#[test]
fn a_thread_marked_as_it_spins_in_a_callback_leaves_all_of_them_and_ends() {
    for (id, x64) in [(0x2655_8100, false), (0x2655_8104, true)] {
        run(id, x64, false, true, true);
    }
}
