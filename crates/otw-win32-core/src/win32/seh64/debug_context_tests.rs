//! The debug registers of an exception's context (#2348): a handler is
//! given its thread's, and the thread goes on with the context's, in a
//! 32-bit and a 64-bit program (trap2301.c, section `debug`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::trap_tests::{step, trap, windows, Thread, AT};
use crate::kernel::debugregs::{self, DebugRegisters};

/// Thread ids of this file's own: the registers are kept by system-wide id.
const FIRST_THREAD: u32 = 0x2348_0000;

const FLAGS: u32 = 0x10;

/// Where a context has ContextFlags and Dr`index` (4: Dr6, 5: Dr7).
fn flags_at(t: &Thread, context: u32) -> u32 {
    if t.x64 { context + 0x30 } else { context }
}

fn put(t: &mut Thread, context: u32, index: u32, value: u32) {
    if t.x64 {
        t.write_u64(context + 0x48 + 8 * index, value.into()).unwrap();
    } else {
        t.write_u32(context + 4 + 4 * index, value).unwrap();
    }
}

fn without_the_flag(t: &mut Thread, context: u32) {
    let at = flags_at(t, context);
    let flags = t.read_u32(at).unwrap();
    assert_ne!(flags & FLAGS, 0, "a CPU's exception has the debug registers");
    t.write_u32(at, flags & !FLAGS).unwrap();
}

/// A breakpoint on the instruction 5 bytes after the trap.
fn arm(t: &mut Thread, context: u32) {
    put(t, context, 0, AT as u32 + 5);
    put(t, context, 5, 1);
}

fn registers(dr0: u64) -> DebugRegisters {
    DebugRegisters { dr: [dr0, 0, 0, 0], dr6: 0, dr7: 1 }
}

/// Dr0, Dr6 (without the breakpoints' bits) and Dr7 of a line of
/// Windows', an address counted from the trap as it is in memory.
fn line(text: &str) -> (u64, u64, u64) {
    let word = |name: &str| {
        let value = text.split(&format!("{name} ")).nth(1).unwrap().split(' ').next().unwrap();
        value.strip_prefix('+').map_or_else(|| u64::from_str_radix(value, 16).unwrap(), |after| AT + after.parse::<u64>().unwrap())
    };
    (word("dr0"), word("dr6") & !0xF, word("dr7"))
}

/// The thread's registers as GetThreadContext gives them.
fn now(t: &Thread) -> (u64, u64, u64) {
    let loaded = debugregs::get(t.id).0.as_loaded(t.x64);
    (loaded.dr[0], loaded.dr6, loaded.dr7)
}

/// Windows' one line for `name`.
fn expected(x64: bool, name: &str) -> (u64, u64, u64) {
    let lines = windows(x64, name);
    assert_eq!(lines.len(), 1, "{name}");
    line(lines[0])
}

/// The breakpoint trap raised in a thread that has `before`, its handler
/// `handler`; the thread after.
fn after(x64: bool, id: u32, before: DebugRegisters, handler: fn(&mut Thread, u32)) -> (u64, u64, u64) {
    let mut thread = Thread::new(x64, FIRST_THREAD + 2 * id + u32::from(x64));
    debugregs::set(thread.id, before.kept(x64), true);
    thread.handler = Some(handler);
    assert_eq!(thread.raise(&trap(3, x64), true), None);
    let now = now(&thread);
    debugregs::forget(thread.id);
    now
}

#[test]
fn a_breakpoint_armed_in_a_handlers_context_is_the_threads() {
    for x64 in [false, true] {
        assert_eq!(after(x64, 1, DebugRegisters::default(), arm), expected(x64, "arm in handler veh 2"), "x64 {x64}");
        let no_flag = |t: &mut Thread, context: u32| {
            arm(t, context);
            without_the_flag(t, context);
        };
        assert_eq!(after(x64, 2, DebugRegisters::default(), no_flag), expected(x64, "arm in handler no-flag after"), "x64 {x64}");
    }
}

#[test]
fn a_breakpoint_armed_by_nt_continue_from_a_handler_is_the_threads() {
    // trap2301.c, section `debug`, "arm by NtContinue" and "arm by
    // NtContinue no-flag" (run 52408664081, #2619): the handler goes on
    // with NtContinue(c, FALSE) instead of returning to the dispatcher.
    fn go_on_by_nt_continue(t: &mut Thread, context: u32) {
        let ctx = ApiContext::default();
        if t.x64 {
            call(&ctx, t, "NtContinue", &[context.into(), 0]).unwrap();
        } else {
            crate::win32::seh32::dispatch(&ctx, t, "NtContinue", &[context, 0]).unwrap();
        }
    }
    for x64 in [false, true] {
        let mut thread = Thread::new(x64, FIRST_THREAD + 0x600 + u32::from(x64));
        debugregs::set(thread.id, DebugRegisters::default(), true);
        thread.handler = Some(|t, context| {
            let pc_at = if t.x64 { context + 0xF8 } else { context + 0xB8 };
            let next = AT + 1;
            if t.x64 {
                t.write_u64(pc_at, next).unwrap();
            } else {
                t.write_u32(pc_at, next as u32).unwrap();
            }
            arm(t, context);
            go_on_by_nt_continue(t, context);
        });
        assert_eq!(thread.raise(&trap(3, x64), true), None);
        assert_eq!(thread.went_on, Some(AT + 1), "x64 {x64}: went on past int3 via NtContinue");
        assert_eq!(now(&thread), expected(x64, "arm in handler veh 2"), "x64 {x64}: arm by NtContinue");
        debugregs::forget(thread.id);

        // Without CONTEXT_DEBUG_REGISTERS: NtContinue leaves the thread's debug registers alone.
        let mut thread = Thread::new(x64, FIRST_THREAD + 0x610 + u32::from(x64));
        debugregs::set(thread.id, DebugRegisters::default(), true);
        thread.handler = Some(|t, context| {
            arm(t, context);
            without_the_flag(t, context);
            go_on_by_nt_continue(t, context);
        });
        assert_eq!(thread.raise(&trap(3, x64), true), None);
        assert_eq!(now(&thread), expected(x64, "arm in handler no-flag after"), "x64 {x64}: arm by NtContinue no-flag");
        debugregs::forget(thread.id);

        // RF in EFlags lets the execute breakpoint at the resumed PC through once via NtContinue too.
        let mut thread = Thread::new(x64, FIRST_THREAD + 0x620 + u32::from(x64));
        debugregs::set(thread.id, registers(AT + 1).kept(x64), true);
        thread.handler = Some(|t, context| {
            t.write_u32(context + if t.x64 { 0x44 } else { 0xC0 }, 0x1_0202).unwrap();
            go_on_by_nt_continue(t, context);
        });
        assert_eq!(thread.raise(&step(1), true), None);
        assert_eq!(thread.went_on, Some(AT + 1));
        assert!(debugregs::execute_hit(thread.id, AT + 1).is_none(), "x64 {x64}: RF via NtContinue lets breakpoint through once");
        assert!(debugregs::execute_hit(thread.id, AT + 1).is_some(), "x64 {x64}: hit the next time");
        debugregs::forget(thread.id);
    }
}

#[test]
fn a_breakpoint_cleared_in_a_handlers_context_is_gone() {
    // What the x86 test went round in: the step at one address for ever.
    for x64 in [false, true] {
        let clear = |t: &mut Thread, context: u32| (0..6).for_each(|index| put(t, context, index, 0));
        assert_eq!(after(x64, 3, registers(AT + 5), clear), expected(x64, "step onto it after"), "x64 {x64}");
    }
}

#[test]
fn the_contexts_registers_win_over_the_handlers_own_set_thread_context() {
    for x64 in [false, true] {
        let clear = |t: &mut Thread, _: u32| debugregs::set(t.id, DebugRegisters::default(), true);
        assert_eq!(after(x64, 4, registers(AT + 5), clear), expected(x64, "self clear, continue veh 2"), "x64 {x64}");
        let no_flag = |t: &mut Thread, context: u32| {
            debugregs::set(t.id, DebugRegisters::default(), true);
            without_the_flag(t, context);
        };
        assert_eq!(after(x64, 5, registers(AT + 5), no_flag), expected(x64, "self clear, continue no-flag after"), "x64 {x64}");
    }
}

#[test]
fn rf_in_the_context_lets_the_breakpoint_there_through_once() {
    for x64 in [false, true] {
        let mut thread = Thread::new(x64, FIRST_THREAD + 0x300 + u32::from(x64));
        debugregs::set(thread.id, registers(AT + 1).kept(x64), true);
        for rf in [false, true] {
            thread.handler = Some(if rf {
                |t, context| t.write_u32(context + if t.x64 { 0x44 } else { 0xC0 }, 0x1_0202).unwrap()
            } else {
                |_, _| {}
            });
            thread.went_on = None;
            assert_eq!(thread.raise(&step(1), true), None);
            assert_eq!(thread.went_on, Some(AT + 1));
            assert_eq!(debugregs::execute_hit(thread.id, AT + 1).is_none(), rf, "x64 {x64}");
            assert!(debugregs::execute_hit(thread.id, AT + 1).is_some(), "x64 {x64}: hit the next time");
        }
        debugregs::forget(thread.id);
    }
}

#[test]
fn addresses_without_an_enable_stay_in_a_32_bit_thread_only() {
    for x64 in [false, true] {
        let far = |t: &mut Thread, context: u32| (0..4).for_each(|index| put(t, context, index, 0x4242_4240 + index));
        assert_eq!(after(x64, 6, DebugRegisters::default(), far), expected(x64, "far4 after"), "x64 {x64}");
    }
}

#[test]
fn a_handler_is_given_its_threads_debug_registers() {
    // Each exception, the thread's registers and Windows' line.
    let cases = [
        (trap as fn(u8, bool) -> _, 0, "arm in handler veh 1", 0xCC),
        (trap, AT + 5, "self clear, continue veh 1", 0xCC),
        (|_, _| step(1), 0x4242_4240, "armed far, f1 veh 1", 0xF1),
        (|_, _| step(1), 0x4242_4240, "armed far, step veh 1", 0x90),
    ];
    for x64 in [false, true] {
        for (raised, dr0, name, instruction) in cases {
            let mut thread = Thread::new(x64, FIRST_THREAD + 0x100 + u32::from(x64));
            thread.write_bytes(AT as u32, &[instruction]).unwrap();
            debugregs::set(thread.id, if dr0 == 0 { DebugRegisters::default() } else { registers(dr0).kept(x64) }, true);
            // The handler writes down what its context holds.
            thread.handler = Some(|t, context| {
                assert_ne!(t.read_u32(flags_at(t, context)).unwrap() & FLAGS, 0);
                let (at, size) = if t.x64 { (context + 0x48, 8) } else { (context + 4, 4) };
                let [dr0, dr6, dr7] = [0, 4, 5].map(|i| t.read_u32(at + size * i).unwrap());
                t.seen = vec![format!("dr0 {dr0:X} dr6 {dr6:X} dr7 {dr7:X}")];
            });
            assert_eq!(thread.raise(&raised(3, x64), true), None);
            assert_eq!(line(&thread.seen[0]), expected(x64, name), "{name}, x64 {x64}");
            debugregs::forget(thread.id);
        }
    }
}

#[test]
fn a_64_bit_programs_raise_exception_has_no_debug_registers() {
    let windows = windows(true, "RaiseException veh 1");
    let flags = u32::from_str_radix(windows[0].split(" cf ").nth(1).unwrap(), 16).unwrap();
    let mut thread = Thread::new(true, FIRST_THREAD + 0x200);
    debugregs::set(thread.id, registers(AT + 5).kept(true), true);
    thread.handler = Some(|t, context| {
        let flags = t.read_u32(context + 0x30).unwrap();
        let eflags = t.read_u32(context + 0x44).unwrap();
        t.seen = vec![format!("rf {} cf {flags:X}", u32::from(eflags & 0x1_0000 != 0))];
    });
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().nt.vectored = vec![(1, 0x5000)];
    call(&ctx, &mut thread, "RaiseException", &[0xE000_2301, 0, 0, 0]).unwrap();
    assert_eq!(thread.seen, [format!("rf 0 cf {flags:X}")]);
    assert_ne!(now(&thread), (0, 0, 0), "and going on from it leaves the thread's");
    debugregs::forget(thread.id);
}

#[test]
fn a_32_bit_programs_raise_exception_has_windows_context_flags_and_debug_registers() {
    let kept = include_str!("../testdata/trap2301-2618-windows.txt")
        .split("[x86]\n")
        .nth(1)
        .unwrap()
        .split("\n[")
        .next()
        .unwrap();
    let veh = kept.lines().find_map(|l| l.strip_prefix("RaiseException veh 1: ")).unwrap();
    let after_line = kept.lines().find_map(|l| l.strip_prefix("RaiseException after: ")).unwrap();
    let expected_cf = u32::from_str_radix(veh.split(" cf ").nth(1).unwrap().split(' ').next().unwrap(), 16).unwrap();
    let mut thread = Thread::new(false, FIRST_THREAD + 0x210);
    debugregs::set(thread.id, DebugRegisters::default(), true);
    thread.handler = Some(|t, context| {
        for index in 0..4 {
            put(t, context, index, 0x4242_4240 + index);
        }
        put(t, context, 5, 0);
    });
    let outcome = eh::raise_from_kernelbase(&mut thread, 0xE000_2301, 0, &[], crate::kernel::memory::KERNELBASE_HANDLE32);
    assert_eq!(outcome.exit_code, None);
    let esp = thread.went_on; // request_resume sets went_on to DISPATCHER, frame is at SP - ...
    let _ = esp;
    // Dispatch the frame eh::raise_from_kernelbase placed below RaiseException's Esp.
    let raise_esp = (0x0E00_0000u32.wrapping_sub(4).wrapping_sub(88)) & !7;
    let base = raise_esp.wrapping_sub(0x40 + 12 + eh::RECORD_SIZE + eh::CONTEXT_ROOM) & !0xF;
    let (record, context) = (thread.read_u32(base + 4).unwrap(), thread.read_u32(base + 8).unwrap());
    thread.went_on = None;
    let handlers = eh::Vectored { exception: vec![0x5000], ..Default::default() };
    assert_eq!(eh::dispatcher_with(&mut thread, record, context, &handlers).exit_code, None);
    assert!(thread.seen[0].ends_with(&format!("tf 0 rf 0 cf {expected_cf:X} dr0 0 dr6 0 dr7 0")), "{}", thread.seen[0]);
    assert_eq!(now(&thread), line(after_line));
    debugregs::forget(thread.id);
}

/// Whether SetThreadContext takes the context a handler was given.
fn note_whether_it_can_be_set(t: &mut Thread, context: u32) {
    let flags = t.read_u32(flags_at(t, context)).unwrap();
    assert_ne!(flags & 0x40, 0, "CONTEXT_XSTATE");
    let x64 = t.x64;
    let taken = crate::win32::nt6::thread_ctx::check_flags(t, context.into(), flags, x64, false, false);
    t.seen = vec![format!("{taken:?}")];
}

#[test]
fn an_exceptions_context_can_be_given_to_set_thread_context() {
    // Its CONTEXT_XSTATE needs a CONTEXT_EX after it: without one the call
    // fails with ERROR_INVALID_PARAMETER (ctx1108.c, #1105, #2618).
    for x64 in [false, true] {
        let mut thread = Thread::new(x64, FIRST_THREAD + 0x500 + u32::from(x64));
        thread.handler = Some(note_whether_it_can_be_set);
        assert_eq!(thread.raise(&trap(1, x64), true), None);
        assert_eq!(thread.seen, ["Ok(())"], "a CPU's exception, x64 {x64}");
        // A function of the system's raising to the vectored handlers.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().nt.vectored = vec![(1, 0x5000)];
        thread.seen.clear();
        let _ = raise_to_vectored(&ctx, &mut thread, "OutputDebugStringA", 0x4001_0006, &[], [0; 2]);
        assert_eq!(thread.seen, ["Ok(())"], "raised to the vectored handlers, x64 {x64}");
    }
    let mut thread = Thread::new(true, FIRST_THREAD + 0x510);
    thread.handler = Some(note_whether_it_can_be_set);
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().nt.vectored = vec![(1, 0x5000)];
    call(&ctx, &mut thread, "RaiseException", &[0xE000_2301, 0, 0, 0]).unwrap();
    assert_eq!(thread.seen, ["Ok(())"], "RaiseException, x64");
}

#[test]
fn an_unwinds_context_names_no_extended_state() {
    // It has no CONTEXT_EX after it: ContextFlags as RtlCaptureContext's,
    // where RtlUnwindEx starts from (unwind1874.c).
    let mut thread = Thread::new(true, FIRST_THREAD + 0x520);
    ctx_write_at(&mut thread, 0x2_0000, &FullRegisters::default(), false);
    assert_eq!(thread.read_u32(0x2_0030), Some(0x10_000F));
}

#[test]
fn a_fault_at_an_armed_execute_breakpoint_goes_on_past_it_once_without_the_handlers_help() {
    // Issue #2618: a fault's context has RF set, so a handler that mends
    // the fault and returns EXCEPTION_CONTINUE_EXECUTION without touching
    // EFlags lets the execute breakpoint at the faulting instruction
    // through once; a trap's context has RF clear.
    for x64 in [false, true] {
        let mut thread = Thread::new(x64, FIRST_THREAD + 0x400 + u32::from(x64));
        debugregs::set(thread.id, registers(AT).kept(x64), true);
        thread.handler = Some(|_, _| {});
        // Fault at AT (`cd01`): RF is 1 in the context, so the breakpoint
        // at AT is let through once when the handler continues.
        thread.went_on = None;
        assert_eq!(thread.raise(&trap(1, x64), true), None);
        assert_eq!(thread.went_on, Some(AT));
        assert!(debugregs::execute_hit(thread.id, AT).is_none(), "x64 {x64}: fault's RF lets AT through once");
        assert!(debugregs::execute_hit(thread.id, AT).is_some(), "x64 {x64}: armed again for the next visit");
        // Trap at AT (`cc`): RF is 0 in the context, so the breakpoint is
        // not bypassed.
        thread.went_on = None;
        assert_eq!(thread.raise(&trap(3, x64), true), None);
        assert_eq!(thread.went_on, Some(AT));
        assert!(debugregs::execute_hit(thread.id, AT).is_some(), "x64 {x64}: trap has RF clear");
        debugregs::forget(thread.id);
    }
}
