//! The trapping instructions and the trap flag in a program on the
//! Unicorn runner, alone and with the interpreter before it, 32-bit and
//! 64-bit: the exceptions its handler sees are the ones Windows' did
//! (trap2301.c, `testdata/trap2301-windows.txt`, #2301).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::interpret::Interpreter;
use super::*;
use crate::eh::Vectored;
use crate::memory::{ApiOutcome, GuestMemoryAt};
use crate::pe::ImportName;
use crate::syscall::Args;
use crate::traps::tests::{kept, line, protection_faults, SET_TF, TRAPS};
use crate::traps::Raised;

const CODE: u64 = 0x0040_0000;
const STACK: u64 = 0x0050_0000;
/// The imports: the dispatcher, the 32-bit program's vectored handler, a
/// function (a system DLL's) and a service's.
const DISPATCHER: u32 = THUNK_BASE;
const HANDLER: u32 = THUNK_BASE + crate::iat::THUNK_STRIDE;
const FUNCTION: u32 = THUNK_BASE + 2 * crate::iat::THUNK_STRIDE;
const SERVICE: u32 = THUNK_BASE + 3 * crate::iat::THUNK_STRIDE;
const TF: u64 = memory::EFLAGS_TF as u64;
const DF: u64 = memory::EFLAGS_DF as u64;
/// What the function answers.
const PROCESS_ID: u32 = 0x1234;
/// The service `SERVICE` is.
const KNOWN_SERVICE: u32 = 0x55;

/// How the handler goes on.
#[derive(Clone, Copy, PartialEq)]
enum GoOn {
    /// At the end of the code (`mov eax, 0x77; ret`), 192 bytes before
    /// the trap, as the probe's; the flags as they are.
    AtTheEnd,
    /// As the context is, the trap flag set for so many exceptions.
    Stepping(usize),
    /// As the context is, the trap flag set but outside the code.
    Inside,
    /// First so far after the trap, then as `Stepping`.
    After(u64, usize),
}

/// The subsystem: a 64-bit program's dispatcher, a 32-bit one's handler
/// (an import, so that both are this code), and the function.
struct Calls {
    /// Where the trap is; the exceptions seen there are `seen`, the ones
    /// outside the code counted.
    base: u64,
    go_on: GoOn,
    x64: bool,
    seen: Rc<RefCell<Vec<String>>>,
    outside: Rc<std::cell::Cell<usize>>,
}

impl Calls {
    /// The handler: notes the exception, says where to go on.
    fn handle(&self, raised: Raised, eflags: &mut u64) -> u64 {
        let pc = raised.pc;
        if pc >= u64::from(THUNK_BASE) {
            self.outside.set(self.outside.get() + 1);
            // (A program that steps everything steps through.)
            if matches!(self.go_on, GoOn::Stepping(count) if self.seen.borrow().len() < count) {
                *eflags |= TF;
            }
            return pc;
        }
        self.seen.borrow_mut().push(line(&raised, self.base, *eflags & TF != 0, self.x64));
        let seen = self.seen.borrow().len();
        match self.go_on {
            GoOn::AtTheEnd if seen == 1 => self.base - 192,
            GoOn::AtTheEnd => pc,
            GoOn::Inside => {
                *eflags |= TF;
                pc
            }
            GoOn::Stepping(count) | GoOn::After(_, count) => {
                if seen < count {
                    *eflags |= TF;
                }
                match self.go_on {
                    GoOn::After(length, _) if seen == 1 => self.base + length,
                    _ => pc,
                }
            }
        }
    }
}

impl SystemCalls for Calls {
    fn arg_count(&self, _dll: &str, name: &ImportName) -> Option<usize> {
        match name.as_str()? {
            "Handler" => Some(1),
            "GetCurrentProcessId" | "NtService" => Some(0),
            _ => None,
        }
    }

    fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, _caller: u32) -> Option<ApiOutcome> {
        if matches!(name.as_str()?, "OTW_DispatchException64" | "Handler") {
            // The registers a handler runs with, whole in both widths, the
            // direction and trap flags clear (#2348).
            let now = memory.full_registers()?;
            assert!((STACK..STACK + 0x1_0000).contains(&now.gpr[4]) && now.rip != 0, "x64 {}: {:#x} {:#x}", self.x64, now.gpr[4], now.rip);
            assert_eq!(now.eflags & (TF | DF), 0, "x64 {}", self.x64);
        }
        match name.as_str()? {
            "OTW_DispatchException64" => {
                let (record, context) = (args.wide(0), args.wide(1));
                let count = u64::from(memory.read_u32_at(record + 0x18)?);
                assert_eq!(memory.read_u32_at(record + 4)?, 0, "ExceptionFlags");
                assert_eq!(memory.read_u32_at(context + 0x30)?, 0x10_005F, "x64 CPU exception ContextFlags");
                let params = (0..count).map(|i| memory.read_ptr_at(record + 0x20 + i * 8)).collect::<Option<Vec<_>>>()?;
                let mut full = crate::context64::decode(&memory.read_bytes_at(context, crate::context64::CONTEXT_SIZE as usize)?);
                let raised = Raised { code: memory.read_u32_at(record)?, address: memory.read_ptr_at(record + 0x10)?, pc: full.rip, params };
                let want_rf = crate::traps::context_eflags(raised.code, 0x202, true) & crate::debugregs::EFLAGS_RF;
                assert_eq!(full.eflags & crate::debugregs::EFLAGS_RF, want_rf, "code {:X} rf", raised.code);
                full.rip = self.handle(raised, &mut full.eflags);
                let _ = memory.write_u32_at(context + 0x44, full.eflags as u32);
                let _ = memory.write_ptr_at(context + 0xF8, full.rip);
                crate::debugregs::from_context(memory, context, true);
                memory.request_resume_full(full);
                Some(ApiOutcome::wide(0, 0))
            }
            "Handler" => {
                let pointers = args.wide(0);
                let (record, context) = (memory.read_u32_at(pointers)?, memory.read_u32_at(pointers + 4)?);
                let mut read = |at: u32| memory.read_u32_at(at.into());
                assert_eq!(read(record + 4)?, 0, "ExceptionFlags");
                assert_eq!(read(context)?, 0x1_007F, "x86 CPU exception ContextFlags");
                let count = read(record + 16)?;
                let params = (0..count).map(|i| read(record + 20 + i * 4).map(u64::from)).collect::<Option<Vec<_>>>()?;
                let raised = Raised { code: read(record)?, address: read(record + 12)?.into(), pc: read(context + crate::eh::CTX_EIP)?.into(), params };
                let mut eflags = read(context + crate::eh::CTX_EFLAGS)?.into();
                let want_rf = crate::traps::context_eflags(raised.code, 0x202, false) & crate::debugregs::EFLAGS_RF;
                assert_eq!(eflags & crate::debugregs::EFLAGS_RF, want_rf, "code {:X} rf", raised.code);
                let pc = self.handle(raised, &mut eflags);
                memory.write_u32_at(u64::from(context + crate::eh::CTX_EIP), pc as u32)?;
                memory.write_u32_at(u64::from(context + crate::eh::CTX_EFLAGS), eflags as u32)?;
                Some(ApiOutcome::new(u32::MAX, 1))
            }
            _ => Some(ApiOutcome::new(PROCESS_ID, 0)),
        }
    }

    fn exception_handlers(&self) -> Vectored {
        Vectored { exception: vec![HANDLER.into()], ..Vectored::default() }
    }

    fn service_thunk(&self, service: u32) -> Option<u64> {
        (service == KNOWN_SERVICE).then(|| crate::thunk::Width::X64.call_of(SERVICE.into()))
    }
}

/// What a run gave: the function's result, the exceptions in the code,
/// how many outside it.
type Ran = (Option<u64>, Vec<String>, usize);

/// Runs `before`, `trap`, some `nop`s, `ret`, EAX `ax`, the trap at `at`
/// in [`CODE`]'s two pages.
fn run(before: &[u8], trap: &[u8], ax: u32, at: u64, go_on: GoOn, x64: bool, interpret: bool) -> Ran {
    let base = CODE + at;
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
    // mov eax, ax; `before`; `trap`; nop...; ret
    let mut code = vec![0xB8];
    code.extend(ax.to_le_bytes());
    code.extend(before);
    let start = base - code.len() as u64;
    code.extend(trap);
    code.extend([0x90; 12]);
    code.push(0xC3);
    uc.mem_write(start, &code).unwrap();
    uc.mem_write(base - 192, &[0xB8, 0x77, 0, 0, 0, 0xC3]).unwrap();
    if !x64 {
        // The thread's block: no frame handlers, the stack's bounds.
        let tib: Vec<u8> = [u32::MAX, STACK as u32 + 0x1_0000, STACK as u32].iter().flat_map(|w| w.to_le_bytes()).collect();
        map_in(&mut uc, &state, u64::from(TIB_BASE), 0x1000).unwrap();
        uc.mem_write(u64::from(TIB_BASE), &tib).unwrap();
    }
    let entry = |name: &str, thunk_va| {
        let dll = if thunk_va == DISPATCHER { KERNEL_DLL } else { "KERNEL32.dll" };
        iat::IatEntry { dll: dll.into(), name: ImportName::ByName(name.into()), slot_va: 0, thunk_va }
    };
    let iat = iat::Iat::from_entries(vec![
        entry(EXCEPTION_DISPATCHER, DISPATCHER),
        entry("Handler", HANDLER),
        entry("GetCurrentProcessId", FUNCTION),
        entry("NtService", SERVICE),
    ]);
    state.borrow_mut().dispatcher = DISPATCHER;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let outside = Rc::new(std::cell::Cell::new(0));
    let calls: Rc<dyn SystemCalls> = Rc::new(Calls { base, go_on, x64, seen: seen.clone(), outside: outside.clone() });
    state.borrow_mut().subsystem = Some(calls.clone());
    install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
    let interpreter = interpret.then(|| Rc::new(Interpreter::new(vec![(u64::from(THUNK_BASE), u64::from(THUNK_BASE) + 0x1000)], 0)));
    state.borrow_mut().interpreter = interpreter;
    uc.reg_write(if x64 { Reg::RSP } else { Reg::ESP }, STACK + 0x8000).unwrap();
    let result = UnicornGuestMemory { uc: &mut uc, run: Some(&state) }.call_guest_full(start, &[], None, None);
    process.space.detach(cursor);
    assert_eq!(state.borrow().error, None, "{trap:02x?}, x64 {x64}, interpreter {interpret}");
    let seen = seen.borrow().clone();
    (result, seen, outside.get())
}

/// 32-bit and 64-bit, on Unicorn alone and with the interpreter.
const CPUS: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

/// In the middle of a page; the instruction's last byte (or its first) at
/// the page's end.
const PLACES: [u64; 3] = [0x200, 0xFFE, 0xFFF];

#[test]
fn every_trap_is_the_exception_windows_raises_wherever_it_is() {
    for (x64, interpret) in CPUS {
        for (name, trap, ax) in TRAPS {
            for at in PLACES {
                let (result, seen, _) = run(&[], trap, ax as u32, at, GoOn::AtTheEnd, x64, interpret);
                assert_eq!(seen, kept(x64, &format!("across {name}")), "{name} at {at:#x}, x64 {x64}, interpreter {interpret}");
                assert_eq!(result, Some(if seen.is_empty() { ax } else { 0x77 }), "{name}, x64 {x64}");
            }
        }
    }
}

#[test]
fn a_trap_under_the_trap_flag_is_one_exception_with_windows_flags() {
    for (x64, interpret) in CPUS {
        for (name, trap, ax) in TRAPS.into_iter().filter(|(name, ..)| *name != "cd2d-1") {
            let (result, seen, _) = run(&SET_TF, trap, ax as u32, 0x200, GoOn::AtTheEnd, x64, interpret);
            assert_eq!(seen, kept(x64, &format!("popf {name}")), "{name}, x64 {x64}, interpreter {interpret}");
            assert_eq!(result, Some(0x77));
        }
    }
}

#[test]
fn a_handler_that_goes_on_after_the_trap_with_the_trap_flag_steps_on() {
    for (x64, interpret) in CPUS {
        for (name, trap) in [("cc", &[0xCC][..]), ("cd2d", &[0xCD, 0x2D])] {
            let (result, seen, _) = run(&[], trap, 0x10, 0x200, GoOn::After(trap.len() as u64, 4), x64, interpret);
            assert_eq!(seen, kept(x64, &format!("over+tf {name}")), "{name}, x64 {x64}, interpreter {interpret}");
            assert_eq!(result, Some(0x10));
        }
    }
}

#[test]
fn the_trap_flag_steps_from_the_instruction_after_popf_as_long_as_it_is_kept() {
    for (x64, interpret) in CPUS {
        for at in PLACES {
            for (name, code, count, ax) in [("popf nops", &[0x90][..], 4, 0), ("popf nops once", &[0x90], 1, 0), ("popf mov", &[0xB8, 0, 0, 0xCD, 0x01], 4, 0x01CD_0000)] {
                let (result, seen, _) = run(&SET_TF, code, 0, at, GoOn::Stepping(count), x64, interpret);
                assert_eq!(seen, kept(x64, name), "{name} at {at:#x}, x64 {x64}, interpreter {interpret}");
                assert_eq!(result, Some(ax));
            }
        }
    }
}

/// `mov eax, function; call eax`, a 64-bit program's with its home area.
fn calling(x64: bool) -> Vec<u8> {
    if x64 {
        [&[0x48, 0xB8][..], &u64::from(FUNCTION).to_le_bytes(), &[0x48, 0x83, 0xEC, 0x28, 0xFF, 0xD0, 0x48, 0x83, 0xC4, 0x28]].concat()
    } else {
        [&[0xB8][..], &FUNCTION.to_le_bytes(), &[0xFF, 0xD0]].concat()
    }
}

#[test]
fn a_step_over_a_call_into_a_system_dll_is_where_it_returns() {
    for (x64, interpret) in CPUS {
        let (result, seen, outside) = run(&SET_TF, &calling(x64), 0, 0x200, GoOn::Stepping(6), x64, interpret);
        assert_eq!(seen, kept(x64, "call GetCurrentProcessId"), "x64 {x64}, interpreter {interpret}");
        // (Its prologue's three instructions, #2530, and its system call.)
        assert_eq!((result, outside), (Some(PROCESS_ID.into()), 4), "the function's instructions, and its answer");
    }
}

#[test]
fn a_trap_flag_dropped_in_the_system_dll_is_no_step_after_the_call() {
    for (x64, interpret) in CPUS {
        let (result, seen, outside) = run(&SET_TF, &calling(x64), 0, 0x200, GoOn::Inside, x64, interpret);
        assert_eq!(seen, kept(x64, "call GetCurrentProcessId once"), "x64 {x64}, interpreter {interpret}");
        assert_eq!((result, outside), (Some(PROCESS_ID.into()), 1));
    }
}

#[test]
fn a_step_over_a_syscall_is_after_it() {
    let service = |number: u32| [&[0xB8][..], &number.to_le_bytes(), &[0x0F, 0x05]].concat();
    for interpret in [false, true] {
        let (result, seen, outside) = run(&SET_TF, &service(0xFF0), 0, 0x200, GoOn::Stepping(6), true, interpret);
        assert_eq!(seen, kept(true, "syscall"), "interpreter {interpret}");
        assert_eq!((result, outside), (Some(crate::abi64::STATUS_INVALID_SYSTEM_SERVICE), 0));
        // One of NTDLL's stubs, `call`ed: OTW's service returns to the
        // stub's caller, where the next step is; none at the thunk.
        // call +7; nop; jmp +7; the stub: mov eax, service; syscall
        let stub = [&[0xE8, 3, 0, 0, 0, 0x90, 0xEB, 7][..], &service(KNOWN_SERVICE)].concat();
        let (result, seen, outside) = run(&SET_TF, &stub, 0, 0x200, GoOn::Stepping(4), true, interpret);
        let at = |line: &String| line.split(" pc ").nth(1).and_then(|rest| rest.split(' ').next()).map(String::from);
        assert_eq!(seen.iter().filter_map(at).collect::<Vec<_>>(), ["+8", "+13", "+5", "+6"], "interpreter {interpret}");
        assert_eq!((result, outside), (Some(PROCESS_ID.into()), 0));
    }
}

#[test]
fn a_program_may_not_run_the_kernels_instructions() {
    // `cli` ran, and nothing told the program (#2348).
    for (x64, interpret) in CPUS {
        // (Unicorn's CPU has no `xsetbv` and takes a null SS in 64-bit
        // code; the interpreter takes any selector for SS.)
        let known = |name: &str| name != "xsetbv" && !((interpret || x64) && name == "mov-ss-0");
        for (name, code, windows) in protection_faults(x64).into_iter().filter(|(name, ..)| known(name)) {
            let (result, seen, _) = run(&[], code, 0, 0x200, GoOn::AtTheEnd, x64, interpret);
            assert_eq!(seen, [windows], "{name}, x64 {x64}, interpreter {interpret}");
            assert_eq!(result, Some(0x77), "{name}");
        }
    }
}

#[test]
fn the_direction_flag_is_back_after_the_handler() {
    // std or cld; int3; pushf; pop eax. (That the handler ran without the
    // flag is `Calls::call`'s to see.)
    for (x64, interpret) in CPUS {
        for (before, df) in [(0xFD, DF), (0xFC, 0)] {
            let (result, seen, _) = run(&[before], &[0xCC, 0x9C, 0x58], 0, 0x200, GoOn::After(1, 0), x64, interpret);
            assert_eq!(seen.len(), 1);
            assert_eq!(result.map(|flags| flags & DF), Some(df), "x64 {x64}, interpreter {interpret}");
        }
    }
}

#[test]
fn a_call_without_the_trap_flag_raises_nothing() {
    for (x64, interpret) in CPUS {
        let (result, seen, outside) = run(&[], &calling(x64), 0, 0x200, GoOn::Stepping(6), x64, interpret);
        assert_eq!((result, seen, outside), (Some(PROCESS_ID.into()), Vec::new(), 0), "x64 {x64}");
    }
}

#[test]
fn continuing_an_exception_preserves_and_restores_xmm_and_x87_registers() {
    // Issue #2618: with CONTEXT_FLOATING_POINT (0x08) and x86's
    // CONTEXT_EXTENDED_REGISTERS (0x20) in ContextFlags (0x10005F /
    // 0x1007F), the exception's CONTEXT holds the thread's live XMM and
    // x87 state, and continuing from it preserves them even when the
    // handler clobbers the live registers.
    struct ClobbersFp {
        x64: bool,
        saw: Rc<RefCell<([u8; 16], u16)>>,
    }
    impl SystemCalls for ClobbersFp {
        fn arg_count(&self, _dll: &str, name: &ImportName) -> Option<usize> {
            (name.as_str()? == "Handler").then_some(1)
        }
        fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, _caller: u32) -> Option<ApiOutcome> {
            match name.as_str()? {
                "OTW_DispatchException64" => {
                    let context = args.wide(1);
                    assert_eq!(memory.read_u32_at(context + 0x30)?, 0x10_005F);
                    let xmm0: [u8; 16] = memory.read_bytes_at(context + 0x1A0, 16)?.try_into().ok()?;
                    let ftw = memory.read_bytes_at(context + 0x104, 1)?[0] as u16;
                    *self.saw.borrow_mut() = (xmm0, ftw);
                    // Clobber live XMM0 and x87 before continuing from the context.
                    let mut clobbered = memory.full_registers()?;
                    clobbered.xmm[0] = [0xEE; 16];
                    clobbered.set_x87_image(&{
                        let mut z = [0u8; 160];
                        z[0..2].copy_from_slice(&0x27Fu16.to_le_bytes());
                        z
                    });
                    memory.set_full_registers(&clobbered);
                    let mut full = crate::context64::decode(&memory.read_bytes_at(context, crate::context64::CONTEXT_SIZE as usize)?);
                    full.rip += 2;
                    memory.request_resume_full(full);
                    Some(ApiOutcome::wide(0, 0))
                }
                "Handler" => {
                    assert!(!self.x64);
                    let pointers = args.wide(0);
                    let context = u64::from(memory.read_u32_at(pointers + 4)?);
                    assert_eq!(memory.read_u32_at(context)?, 0x1_007F);
                    let xmm0: [u8; 16] = memory.read_bytes_at(context + 0xCC + 160, 16)?.try_into().ok()?;
                    let full_tag = memory.read_u32_at(context + 0x1C + 8)? as u16;
                    *self.saw.borrow_mut() = (xmm0, full_tag);
                    let mut clobbered = memory.full_registers()?;
                    clobbered.xmm[0] = [0xEE; 16];
                    clobbered.set_x87_image(&{
                        let mut z = [0u8; 160];
                        z[0..2].copy_from_slice(&0x27Fu16.to_le_bytes());
                        z
                    });
                    memory.set_full_registers(&clobbered);
                    let eip = memory.read_u32_at(context + u64::from(crate::eh::CTX_EIP))?;
                    memory.write_u32_at(context + u64::from(crate::eh::CTX_EIP), eip + 2)?;
                    Some(ApiOutcome::new(u32::MAX, 1))
                }
                _ => None,
            }
        }
        fn exception_handlers(&self) -> Vectored {
            Vectored { exception: vec![HANDLER.into()], ..Vectored::default() }
        }
    }
    for x64 in [false, true] {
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
        if !x64 {
            let tib: Vec<u8> = [u32::MAX, STACK as u32 + 0x1_0000, STACK as u32].iter().flat_map(|w| w.to_le_bytes()).collect();
            map_in(&mut uc, &state, u64::from(TIB_BASE), 0x1000).unwrap();
            uc.mem_write(u64::from(TIB_BASE), &tib).unwrap();
        }
        // Data at CODE + 0x900: 16 bytes for XMM0; CODE + 0x920: 16 bytes
        // output for XMM0; CODE + 0x940: 4 bytes output for `fistp dword`.
        let pattern: [u8; 16] = core::array::from_fn(|i| 0x10 + i as u8);
        uc.mem_write(CODE + 0x900, &pattern).unwrap();
        // fninit; fldpi; mov edx, CODE+0x900; movups xmm0, [edx]; cd 01;
        // mov edx, CODE+0x900; movups [edx+0x20], xmm0; fistp dword [edx+0x40]; mov eax, [edx+0x40]; ret
        let addr = (CODE as u32 + 0x900).to_le_bytes();
        let code = [
            &[0xDB, 0xE3, 0xD9, 0xEB, 0xBA][..], &addr,
            &[0x0F, 0x10, 0x02, 0xCD, 0x01, 0xBA], &addr,
            &[0x0F, 0x11, 0x42, 0x20, 0xDB, 0x5A, 0x40, 0x8B, 0x42, 0x40, 0xC3],
        ].concat();
        uc.mem_write(CODE + 0x100, &code).unwrap();
        let iat = iat::Iat::from_entries(vec![
            iat::IatEntry { dll: KERNEL_DLL.into(), name: ImportName::ByName(EXCEPTION_DISPATCHER.into()), slot_va: 0, thunk_va: DISPATCHER },
            iat::IatEntry { dll: "KERNEL32.dll".into(), name: ImportName::ByName("Handler".into()), slot_va: 0, thunk_va: HANDLER },
        ]);
        state.borrow_mut().dispatcher = DISPATCHER;
        let saw = Rc::new(RefCell::new(([0u8; 16], 0u16)));
        let calls: Rc<dyn SystemCalls> = Rc::new(ClobbersFp { x64, saw: saw.clone() });
        state.borrow_mut().subsystem = Some(calls.clone());
        install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
        uc.reg_write(if x64 { Reg::RSP } else { Reg::ESP }, STACK + 0x8000).unwrap();
        let result = UnicornGuestMemory { uc: &mut uc, run: Some(&state) }.call_guest_full(CODE + 0x100, &[], None, None);
        let out_xmm = uc.mem_read_as_vec(CODE + 0x920, 16).unwrap();
        process.space.detach(cursor);
        assert_eq!(result, Some(3), "x64 {x64}: ST0 = pi rounded to 3");
        assert_eq!(out_xmm, pattern, "x64 {x64}: XMM0 restored from context");
        assert_eq!(saw.borrow().0, pattern, "x64 {x64}: handler saw XMM0 in context");
        assert_ne!(saw.borrow().1, if x64 { 0 } else { 0xFFFF }, "x64 {x64}: handler saw non-empty ST0 in context");
    }
}

#[test]
fn ud2_under_the_trap_flag_and_with_armed_debug_registers_matches_windows() {
    // `trap2301.c` run 52408664081 (`popf ud2` and `armed far, ud2`, #2617).
    for (x64, interpret) in CPUS {
        for at in PLACES {
            let (result, seen, _) = run(&SET_TF, &[0x0F, 0x0B], 0, at, GoOn::AtTheEnd, x64, interpret);
            let expected: &[&str] = if x64 {
                &[
                    "code C000001D flags 0 addr +0 pc +0 params 0 tf 1",
                    "code 80000004 flags 0 addr -187 pc -187 params 0 tf 0",
                ]
            } else {
                &["code C000001D flags 0 addr +0 pc +0 params 0 tf 0"]
            };
            assert_eq!(seen, expected, "popf ud2 at {at:#x}, x64 {x64}, interpreter {interpret}");
            assert_eq!(result, Some(0x77));
        }
    }
    const THREAD: u32 = 0x2617_0001;
    struct NotesDebug {
        x64: bool,
        base: u64,
        saw: Rc<RefCell<Vec<String>>>,
    }
    impl SystemCalls for NotesDebug {
        fn arg_count(&self, _dll: &str, name: &ImportName) -> Option<usize> {
            (name.as_str()? == "Handler").then_some(1)
        }
        fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, _caller: u32) -> Option<ApiOutcome> {
            match name.as_str()? {
                "OTW_DispatchException64" => {
                    assert!(self.x64);
                    let (record, context) = (args.wide(0), args.wide(1));
                    let (code, flags, count) = (memory.read_u32_at(record)?, memory.read_u32_at(record + 4)?, memory.read_u32_at(record + 0x18)?);
                    let addr = memory.read_ptr_at(record + 0x10)? as i64 - self.base as i64;
                    let cf = memory.read_u32_at(context + 0x30)?;
                    let eflags = memory.read_u32_at(context + 0x44)?;
                    let [dr0, dr6, dr7] = [0, 4, 5].map(|i| memory.read_ptr_at(context + 0x48 + i * 8).unwrap());
                    let mut full = crate::context64::decode(&memory.read_bytes_at(context, crate::context64::CONTEXT_SIZE as usize)?);
                    let pc = full.rip as i64 - self.base as i64;
                    self.saw.borrow_mut().push(format!(
                        "code {code:08X} flags {flags:X} addr {addr:+} pc {pc:+} params {count} tf {} rf {} cf {cf:X} dr0 {dr0:X} dr6 {dr6:X} dr7 {dr7:X}",
                        u32::from(eflags & 0x100 != 0),
                        u32::from(eflags & 0x1_0000 != 0),
                    ));
                    full.rip = self.base - 192;
                    crate::debugregs::from_context(memory, context, true);
                    memory.request_resume_full(full);
                    Some(ApiOutcome::wide(0, 0))
                }
                "Handler" => {
                    assert!(!self.x64);
                    let pointers = args.wide(0);
                    let (record, context) = (u64::from(memory.read_u32_at(pointers)?), u64::from(memory.read_u32_at(pointers + 4)?));
                    let (code, flags, count) = (memory.read_u32_at(record)?, memory.read_u32_at(record + 4)?, memory.read_u32_at(record + 16)?);
                    let addr = memory.read_u32_at(record + 12)? as i64 - self.base as i64;
                    let cf = memory.read_u32_at(context)?;
                    let pc = memory.read_u32_at(context + u64::from(crate::eh::CTX_EIP))? as i64 - self.base as i64;
                    let eflags = memory.read_u32_at(context + u64::from(crate::eh::CTX_EFLAGS))?;
                    let [dr0, dr6, dr7] = [0, 4, 5].map(|i| memory.read_u32_at(context + 4 + i * 4).unwrap());
                    self.saw.borrow_mut().push(format!(
                        "code {code:08X} flags {flags:X} addr {addr:+} pc {pc:+} params {count} tf {} rf {} cf {cf:X} dr0 {dr0:X} dr6 {dr6:X} dr7 {dr7:X}",
                        u32::from(eflags & 0x100 != 0),
                        u32::from(eflags & 0x1_0000 != 0),
                    ));
                    memory.write_u32_at(context + u64::from(crate::eh::CTX_EIP), (self.base - 192) as u32)?;
                    Some(ApiOutcome::new(u32::MAX, 1))
                }
                _ => None,
            }
        }
        fn exception_handlers(&self) -> Vectored {
            Vectored { exception: vec![HANDLER.into()], ..Vectored::default() }
        }
    }
    for (x64, interpret) in CPUS {
        let base = CODE + 0x200;
        let process = ProcessShared::new(false);
        let mut uc = thread_cpu(x64).unwrap();
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        state.borrow_mut().x64 = x64;
        state.borrow_mut().running = vec![THREAD];
        let cursor = process.space.attach(&mut uc);
        state.borrow_mut().cursor = Some(cursor);
        let flags = state.borrow().flags.clone();
        process.space.register(cursor, uc.get_handle() as usize, flags);
        map_in(&mut uc, &state, CODE, 0x2000).unwrap();
        map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
        map_in(&mut uc, &state, THUNK_BASE as u64, 0x1000).unwrap();
        uc.mem_write(THUNK_BASE as u64, &crate::thunk::Width::of(x64, false).page()).unwrap();
        uc.mem_write(base - 192, &[0xB8, 0x77, 0, 0, 0, 0xC3]).unwrap();
        uc.mem_write(base, &[0x0F, 0x0B, 0xC3]).unwrap();
        if !x64 {
            let tib: Vec<u8> = [u32::MAX, STACK as u32 + 0x1_0000, STACK as u32].iter().flat_map(|w| w.to_le_bytes()).collect();
            map_in(&mut uc, &state, u64::from(TIB_BASE), 0x1000).unwrap();
            uc.mem_write(u64::from(TIB_BASE), &tib).unwrap();
        }
        crate::debugregs::set(THREAD, crate::debugregs::DebugRegisters { dr: [0x4242_4240, 0, 0, 0], dr6: 0, dr7: 1 }.kept(x64), true);
        let iat = iat::Iat::from_entries(vec![
            iat::IatEntry { dll: KERNEL_DLL.into(), name: ImportName::ByName(EXCEPTION_DISPATCHER.into()), slot_va: 0, thunk_va: DISPATCHER },
            iat::IatEntry { dll: "KERNEL32.dll".into(), name: ImportName::ByName("Handler".into()), slot_va: 0, thunk_va: HANDLER },
        ]);
        state.borrow_mut().dispatcher = DISPATCHER;
        let saw = Rc::new(RefCell::new(Vec::new()));
        let calls: Rc<dyn SystemCalls> = Rc::new(NotesDebug { x64, base, saw: saw.clone() });
        state.borrow_mut().subsystem = Some(calls.clone());
        install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
        state.borrow_mut().interpreter = interpret.then(|| Rc::new(Interpreter::new(vec![(u64::from(THUNK_BASE), u64::from(THUNK_BASE) + 0x1000)], 0)));
        uc.reg_write(if x64 { Reg::RSP } else { Reg::ESP }, STACK + 0x8000).unwrap();
        let result = UnicornGuestMemory { uc: &mut uc, run: Some(&state) }.call_guest_full(base, &[], None, None);
        crate::debugregs::forget(THREAD);
        process.space.detach(cursor);
        assert_eq!(result, Some(0x77), "armed far, ud2: x64 {x64}, interpreter {interpret}");
        let expected = if x64 {
            "code C000001D flags 0 addr +0 pc +0 params 0 tf 0 rf 1 cf 10005F dr0 42424240 dr6 FFFF0FF0 dr7 401"
        } else {
            "code C000001D flags 0 addr +0 pc +0 params 0 tf 0 rf 1 cf 1007F dr0 42424240 dr6 FFFF0FF0 dr7 1"
        };
        assert_eq!(*saw.borrow(), [expected], "armed far, ud2: x64 {x64}, interpreter {interpret}");
    }
}

#[test]
fn a_fault_at_an_execute_breakpoint_resumes_past_the_breakpoint_once() {
    // Issue #2618 on Unicorn (`hwbreak` + `debugregs::from_context`): Dr0
    // is armed at `mov eax, [ebx]` (`ebx` = 0). First the execute
    // breakpoint fires (80000004, RF 0); its handler sets RF to step into
    // the instruction. Then `mov eax, [0]` faults (C0000005, RF 1 in its
    // context); its handler mends EBX/RBX without touching EFlags, and the
    // instruction runs without hitting the execute breakpoint a second time.
    /// This test's own thread: the debug registers are kept by thread id
    /// for the whole test process.
    const THREAD: u32 = 0x2618_0001;
    struct MendsFault {
        x64: bool,
        valid: u64,
        events: Rc<RefCell<Vec<(u32, bool)>>>,
    }
    impl SystemCalls for MendsFault {
        fn arg_count(&self, _dll: &str, name: &ImportName) -> Option<usize> {
            (name.as_str()? == "Handler").then_some(1)
        }
        fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, _caller: u32) -> Option<ApiOutcome> {
            match name.as_str()? {
                "OTW_DispatchException64" => {
                    let (record, context) = (args.wide(0), args.wide(1));
                    let code = memory.read_u32_at(record)?;
                    let mut full = crate::context64::decode(&memory.read_bytes_at(context, crate::context64::CONTEXT_SIZE as usize)?);
                    let rf = full.eflags & crate::debugregs::EFLAGS_RF != 0;
                    self.events.borrow_mut().push((code, rf));
                    assert!(self.events.borrow().len() <= 3, "re-triggered breakpoint loop");
                    if code == crate::traps::STATUS_SINGLE_STEP {
                        full.eflags |= crate::debugregs::EFLAGS_RF;
                        memory.write_u32_at(context + 0x44, full.eflags as u32)?;
                    } else {
                        full.gpr[3] = self.valid; // RBX
                        memory.write_u64_at(context + 0x90, self.valid)?;
                    }
                    crate::debugregs::from_context(memory, context, true);
                    memory.request_resume_full(full);
                    Some(ApiOutcome::wide(0, 0))
                }
                "Handler" => {
                    assert!(!self.x64);
                    let pointers = args.wide(0);
                    let (record, context) = (u64::from(memory.read_u32_at(pointers)?), u64::from(memory.read_u32_at(pointers + 4)?));
                    let code = memory.read_u32_at(record)?;
                    let eflags = memory.read_u32_at(context + u64::from(crate::eh::CTX_EFLAGS))?;
                    self.events.borrow_mut().push((code, u64::from(eflags) & crate::debugregs::EFLAGS_RF != 0));
                    assert!(self.events.borrow().len() <= 3, "re-triggered breakpoint loop");
                    if code == crate::traps::STATUS_SINGLE_STEP {
                        memory.write_u32_at(context + u64::from(crate::eh::CTX_EFLAGS), eflags | crate::debugregs::EFLAGS_RF as u32)?;
                    } else {
                        memory.write_u32_at(context + u64::from(crate::eh::CTX_EBX), self.valid as u32)?;
                    }
                    Some(ApiOutcome::new(u32::MAX, 1))
                }
                _ => None,
            }
        }
        fn exception_handlers(&self) -> Vectored {
            Vectored { exception: vec![HANDLER.into()], ..Vectored::default() }
        }
    }
    for x64 in [false, true] {
        let process = ProcessShared::new(false);
        let mut uc = thread_cpu(x64).unwrap();
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        state.borrow_mut().x64 = x64;
        state.borrow_mut().running = vec![THREAD];
        let cursor = process.space.attach(&mut uc);
        state.borrow_mut().cursor = Some(cursor);
        let flags = state.borrow().flags.clone();
        process.space.register(cursor, uc.get_handle() as usize, flags);
        map_in(&mut uc, &state, CODE, 0x2000).unwrap();
        map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
        map_in(&mut uc, &state, THUNK_BASE as u64, 0x1000).unwrap();
        uc.mem_write(THUNK_BASE as u64, &crate::thunk::Width::of(x64, false).page()).unwrap();
        if !x64 {
            let tib: Vec<u8> = [u32::MAX, STACK as u32 + 0x1_0000, STACK as u32].iter().flat_map(|w| w.to_le_bytes()).collect();
            map_in(&mut uc, &state, u64::from(TIB_BASE), 0x1000).unwrap();
            uc.mem_write(u64::from(TIB_BASE), &tib).unwrap();
        }
        let valid = CODE + 0x900;
        uc.mem_write(valid, &0x77u32.to_le_bytes()).unwrap();
        // xor ebx, ebx; at CODE + 0x102: mov eax, [ebx]/[rbx]; ret
        let fault_at = CODE + 0x102;
        uc.mem_write(CODE + 0x100, &[0x31, 0xDB, 0x8B, 0x03, 0xC3]).unwrap();
        crate::debugregs::set(THREAD, crate::debugregs::DebugRegisters { dr: [fault_at, 0, 0, 0], dr6: 0, dr7: 1 }.kept(x64), true);
        let iat = iat::Iat::from_entries(vec![
            iat::IatEntry { dll: KERNEL_DLL.into(), name: ImportName::ByName(EXCEPTION_DISPATCHER.into()), slot_va: 0, thunk_va: DISPATCHER },
            iat::IatEntry { dll: "KERNEL32.dll".into(), name: ImportName::ByName("Handler".into()), slot_va: 0, thunk_va: HANDLER },
        ]);
        state.borrow_mut().dispatcher = DISPATCHER;
        let events = Rc::new(RefCell::new(Vec::new()));
        let calls: Rc<dyn SystemCalls> = Rc::new(MendsFault { x64, valid, events: events.clone() });
        state.borrow_mut().subsystem = Some(calls.clone());
        install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
        uc.reg_write(if x64 { Reg::RSP } else { Reg::ESP }, STACK + 0x8000).unwrap();
        let result = UnicornGuestMemory { uc: &mut uc, run: Some(&state) }.call_guest_full(CODE + 0x100, &[], None, None);
        crate::debugregs::forget(THREAD);
        process.space.detach(cursor);
        assert_eq!(result, Some(0x77), "x64 {x64}");
        assert_eq!(*events.borrow(), [(crate::traps::STATUS_SINGLE_STEP, false), (crate::eh::STATUS_ACCESS_VIOLATION, true)], "x64 {x64}");
    }
}
