//! A thread marked to end while it is inside callbacks (#2655), as ARM64
//! code: it leaves them one after the other, none of the program's code
//! running on, and ends at its top level (`cpu::leave_tests` for x86).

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

fn words(code: &[u32]) -> Vec<u8> {
    code.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// Runs a program two callbacks deep, thread `id` marked there: by a call
/// of its own, or in its own code (`spins`), as by another thread.
fn run(id: u32, worker: bool, spins: bool) {
    let process = ProcessShared::new(false);
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.reg_write(Reg::CPACR_EL1, CPACR_FPEN_ALL).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    {
        let mut state = state.borrow_mut();
        (state.worker, state.running) = (worker, vec![id]);
    }
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
    map_in(&mut uc, &state, THUNK_BASE as u64, 0x1000).unwrap();
    // svc #0
    uc.mem_write(THUNK_BASE as u64, &crate::thunk::Width::Arm64.page()).unwrap();
    for (at, thunk) in [(CODE, OUTER), (OUTER_CALLBACK.into(), INNER), (INNER_CALLBACK.into(), LEAVE)] {
        // stp x29, x30, [sp, #-16]!; movz x16, THUNK; movk x16, THUNK >> 16;
        // blr x16; movz x0, STACK >> 16; str x0, [x0];
        // ldp x29, x30, [sp], #16; ret
        let (low, high) = (0xD280_0010 | (thunk & 0xFFFF) << 5, 0xF2A0_0010 | (thunk >> 16) << 5);
        let mark = 0xD2A0_0000 | ((STACK >> 16) as u32) << 5;
        uc.mem_write(at, &words(&[0xA9BF_7BFD, low, high, 0xD63F_0200, mark, 0xF900_0000, 0xA8C1_7BFD, 0xD65F_03C0])).unwrap();
    }
    if spins {
        // b .
        uc.mem_write(INNER_CALLBACK.into(), &words(&[0x1400_0000])).unwrap();
        uc.add_code_hook(INNER_CALLBACK.into(), INNER_CALLBACK.into(), move |uc, _, _| {
            terminate::mark(id, 4);
            let _ = uc.emu_stop();
        })
        .unwrap();
    }
    let entry = |name: &str, thunk_va| crate::iat::IatEntry { dll: "KERNEL32.dll".into(), name: ImportName::ByName(name.into()), slot_va: 0, thunk_va };
    let iat = crate::iat::Iat::from_entries(vec![entry("Outer", OUTER), entry("Inner", INNER), entry("Leave", LEAVE)]);
    let seen = Seen::default();
    let calls: Rc<dyn SystemCalls> = Rc::new(Calls { seen: seen.clone() });
    install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
    uc.reg_write(Reg::SP, TOP).unwrap();
    uc.reg_write(Reg::X19, 0x5555).unwrap();

    // (The program itself is the outermost level here.)
    let mut memory = Arm64GuestMemory { uc: &mut uc, run: Some(&state) };
    assert_eq!(memory.call_guest_full(CODE, &[]), None);
    assert_eq!(memory.read_u32(STACK as u32), Some(0), "none of its code ran on");
    assert_eq!(*seen.borrow(), [("Inner".to_string(), None), ("Outer".to_string(), None)]);
    assert_eq!((uc.reg_read(Reg::SP).unwrap(), uc.reg_read(Reg::X19).unwrap()), (TOP, 0x5555));
    {
        let state = state.borrow();
        assert!(state.levels.is_empty() && state.callback_depth == 0 && state.resume.is_none());
        assert!(state.error.is_none() && state.exit_code.is_none() && state.thread_signal.is_none());
        let ends = if worker { Ends::Thread(4) } else { Ends::First(4) };
        assert_eq!(terminated_here(&state), Some(ends), "out of its callbacks it ends");
    }
    terminate::forget(id);
    process.space.detach(cursor);
}

#[test]
fn a_thread_marked_in_a_callback_leaves_all_of_them_and_ends() {
    run(0x2655_9000, true, false);
    run(0x2655_9004, false, false);
}

#[test]
fn a_thread_marked_as_it_spins_in_a_callback_leaves_all_of_them_and_ends() {
    run(0x2655_9100, true, true);
}
