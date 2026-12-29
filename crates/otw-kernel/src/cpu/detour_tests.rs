//! An import detoured by the program (#2530), run by the Unicorn runner as
//! 32-bit and as 64-bit code: a call of the import's address runs the
//! hook, the trampoline (the thunk's first instructions copied, a jump
//! back) makes the system call, and a call the system makes again goes on
//! at the system call, not through the hook once more.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::memory::ApiOutcome;
use crate::pe::ImportName;
use crate::syscall::Args;
use crate::thunk::{testing::detour, Width};
use std::cell::Cell;

const CODE: u32 = 0x0040_0000;
const HOOK: u32 = CODE + 0x400;
const TRAMPOLINE: u32 = CODE + 0x800;
/// How many times the hook ran.
const COUNT: u32 = CODE + 0xC00;
const STACK: u64 = 0x0050_0000;
/// The import: not the first, its neighbours are imports too.
const FUNCTION: u32 = THUNK_BASE + iat::THUNK_STRIDE;

/// The subsystem: `Double` returns twice its argument, after a wait when
/// `waits` says so; `Before` and `After` are its neighbours.
struct Calls {
    waits: Rc<Cell<bool>>,
    made: Rc<Cell<usize>>,
}

impl SystemCalls for Calls {
    fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
        Some(1)
    }

    fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, _caller: u32) -> Option<ApiOutcome> {
        self.made.set(self.made.get() + 1);
        if self.waits.replace(false) {
            assert!(memory.yield_now(), "the call can be made again");
            return Some(ApiOutcome::new(0, 0));
        }
        let factor = [("Before", 10), ("Double", 2), ("After", 20)].into_iter().find(|(n, _)| Some(*n) == name.as_str())?.1;
        Some(ApiOutcome::new(args.wide(0) as u32 * factor, 1))
    }
}

struct Cpu {
    process: Arc<ProcessShared>,
    uc: Unicorn<'static, ()>,
    state: Rc<RefCell<RunState<'static>>>,
    cursor: Cursor,
    waits: Rc<Cell<bool>>,
    made: Rc<Cell<usize>>,
    x64: bool,
}

impl Cpu {
    fn new(x64: bool) -> Self {
        let process = ProcessShared::new(false);
        let mut uc = thread_cpu(x64).unwrap();
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        state.borrow_mut().x64 = x64;
        state.borrow_mut().running = vec![1];
        let cursor = process.space.attach(&mut uc);
        state.borrow_mut().cursor = Some(cursor);
        let flags = state.borrow().flags.clone();
        process.space.register(cursor, uc.get_handle() as usize, flags);
        for (at, size) in [(CODE.into(), 0x1000), (STACK, 0x1_0000), (THUNK_BASE.into(), 0x1000), (SENTINEL_BASE.into(), 0x1000)] {
            map_in(&mut uc, &state, at, size).unwrap();
        }
        uc.mem_write(THUNK_BASE.into(), &Width::of(x64, false).page()).unwrap();
        // (As `build` writes them: where a run ends.)
        uc.mem_write(SENTINEL_BASE.into(), &[0xC3]).unwrap();
        uc.mem_write(YIELD_ADDRESS.into(), &[0xC3]).unwrap();
        let entry = |(index, name): (u32, &str)| iat::IatEntry {
            dll: "TEST.dll".into(),
            name: ImportName::ByName(name.into()),
            slot_va: 0,
            thunk_va: THUNK_BASE + index * iat::THUNK_STRIDE,
        };
        let iat = iat::Iat::from_entries([(0, "Before"), (1, "Double"), (2, "After")].map(entry).into());
        let (waits, made) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
        let calls: Rc<dyn SystemCalls> = Rc::new(Calls { waits: waits.clone(), made: made.clone() });
        install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
        uc.reg_write(if x64 { Reg::RSP } else { Reg::ESP }, STACK + 0x8000).unwrap();
        Self { process, uc, state, cursor, waits, made, x64 }
    }

    /// `at`(`argument`), called as the program calls an import.
    fn call(&mut self, at: u32, argument: u64) -> Option<u64> {
        let mut memory = UnicornGuestMemory { uc: &mut self.uc, run: Some(&self.state) };
        let result = memory.call_guest_full(at.into(), &[argument], None, None);
        assert_eq!(self.state.borrow().error, None);
        result
    }

    /// The program's hook library at work: `Double` detoured to code that
    /// counts itself, calls the trampoline and adds 0x100.
    fn detour(&mut self) {
        let call = |mut code: Vec<u8>| {
            code.push(0xB8); // mov eax, the trampoline; call eax; add eax, 0x100
            code.extend(TRAMPOLINE.to_le_bytes());
            code.extend([0xFF, 0xD0, 0x05, 0x00, 0x01, 0x00, 0x00]);
            code
        };
        let count = COUNT.to_le_bytes();
        let hook = if self.x64 {
            // inc dword [COUNT]; sub rsp, 0x28; ...; add rsp, 0x28; ret
            let start = [&[0xFF, 0x04, 0x25][..], &count, &[0x48, 0x83, 0xEC, 0x28]].concat();
            [call(start), vec![0x48, 0x83, 0xC4, 0x28, 0xC3]].concat()
        } else {
            // inc dword [COUNT]; push [esp+4]; ...; ret 4
            let start = [&[0xFF, 0x05][..], &count, &[0xFF, 0x74, 0x24, 0x04]].concat();
            [call(start), vec![0xC2, 0x04, 0x00]].concat()
        };
        self.uc.mem_write(HOOK.into(), &hook).unwrap();
        let code = self.uc.mem_read_as_vec(FUNCTION.into(), 32).unwrap();
        let detour = detour(Width::of(self.x64, false), &code, FUNCTION.into(), HOOK.into(), TRAMPOLINE.into()).expect("a detour");
        self.uc.mem_write(TRAMPOLINE.into(), &detour.trampoline).unwrap();
        self.uc.mem_write(FUNCTION.into(), &detour.patch).unwrap();
        // (FlushInstructionCache.)
        UnicornGuestMemory { uc: &mut self.uc, run: Some(&self.state) }.flush_instruction_cache(FUNCTION.into(), detour.patch.len() as u64);
    }

    fn hooked(&self) -> u8 {
        self.uc.mem_read_as_vec(COUNT.into(), 1).unwrap()[0]
    }
}

impl Drop for Cpu {
    fn drop(&mut self) {
        self.process.space.detach(self.cursor);
    }
}

#[test]
fn a_detoured_import_runs_the_hook_and_works_through_the_trampoline() {
    for x64 in [false, true] {
        let mut cpu = Cpu::new(x64);
        assert_eq!(cpu.call(FUNCTION, 5), Some(10), "x64 {x64}: as OTW has it");
        cpu.detour();
        assert_eq!(cpu.call(FUNCTION, 5), Some(0x100 + 10), "x64 {x64}: hooked");
        assert_eq!(cpu.hooked(), 1);
        assert_eq!(cpu.call(TRAMPOLINE, 6), Some(12), "x64 {x64}: past the hook");
        assert_eq!((cpu.hooked(), cpu.made.get()), (1, 3));
        // Its neighbours are not in the way.
        assert_eq!(cpu.call(THUNK_BASE, 5), Some(50), "x64 {x64}");
        assert_eq!(cpu.call(FUNCTION + iat::THUNK_STRIDE, 5), Some(100), "x64 {x64}");
        assert_eq!(cpu.hooked(), 1);
    }
}

#[test]
fn a_call_made_again_after_a_wait_is_not_hooked_again() {
    for x64 in [false, true] {
        let mut cpu = Cpu::new(x64);
        cpu.detour();
        // The program: Double(7), to the end of its code.
        let mut program: Vec<u8> = if x64 { vec![0x48, 0x83, 0xEC, 0x28, 0xB9, 7, 0, 0, 0] } else { vec![0x6A, 7] };
        program.push(0xB8);
        program.extend(FUNCTION.to_le_bytes());
        program.extend([0xFF, 0xD0]);
        let end = CODE + program.len() as u32;
        program.push(0xF4);
        cpu.uc.mem_write(CODE.into(), &program).unwrap();
        cpu.state.borrow_mut().can_yield = true;
        cpu.waits.set(true);
        let lock = cpu.process.lock.clone();
        let _hold = lock::Hold::new(&lock);
        emulate(&mut cpu.uc, &cpu.state, CODE.into(), YIELD_ADDRESS, 0, 0).unwrap();
        assert!(cpu.state.borrow().yielded, "x64 {x64}");
        assert_eq!((cpu.hooked(), cpu.made.get()), (1, 1));
        let again = cpu.state.borrow().yield_eip;
        assert_eq!(u64::from(again), Width::of(x64, false).call_of(FUNCTION.into()), "x64 {x64}: at the system call");
        emulate(&mut cpu.uc, &cpu.state, again.into(), end, 0, 0).unwrap();
        assert_eq!(cpu.uc.reg_read(Reg::EAX).unwrap() as u32, 0x100 + 14, "x64 {x64}");
        assert_eq!((cpu.hooked(), cpu.made.get()), (1, 2), "x64 {x64}: one call, asked of the system twice");
    }
}
