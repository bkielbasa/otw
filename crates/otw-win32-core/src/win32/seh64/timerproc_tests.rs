//! An exception in a timer's procedure (#2625) in a 64-bit program, as
//! `timer2625.c` had it on Windows: DispatchMessage takes it, or with the
//! suppression off the program's frames round it do.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::collided_tests::*;
use super::test_support::*;
use super::*;
use crate::win32::user::{self, timerproc_cases::*};
use crate::win32::{GuestMessage, GuestWindow};

const WM_TIMER: u32 = 0x113;
const WM_USER: u32 = 0x400;
const HWND: u32 = 0x200;
/// The filter and the block of the `__except` round DispatchMessage, the
/// procedure's `__finally` and the one inside it that raises.
const FILTER: u64 = BASE + 0x8100;
const BLOCK: u64 = BASE + 0x1080;
const FINALLY: u64 = BASE + 0x8300;
const RAISING_FINALLY: u64 = BASE + 0x8400;
const WATCHER: u64 = BASE + 0x8500;
const TOP: u64 = BASE + 0x8600;
/// The timers' procedures, and a window's: each a function with 0x28 bytes
/// of stack, calling out from its offset 0x10.
const TIMER: u64 = BASE + 0x2000;
const INNER: u64 = BASE + 0x3000;
const WINDOW_PROC: u64 = BASE + 0x4000;
/// The stack pointer of the function that calls DispatchMessage.
const MAIN_SP: u64 = 0x0080_0000;

/// What the program's functions do when they are called back.
fn body(memory: &mut Nested, ctx: &ApiContext, func: u64) {
    let sp = memory.regs.gpr[4] - 0x28;
    memory.write_u64(sp as u32 - 8, func + 0x15).unwrap();
    memory.regs.gpr[4] = sp - 8;
    let what = memory.what;
    let (code, noncontinuable, fault) = match func {
        INNER => (OWN2, false, false),
        WINDOW_PROC => (OWN, false, false),
        _ => raises(what),
    };
    if func == TIMER && what == "inner_timer" {
        let ret = user::dispatch_message(ctx, memory, GuestMessage { hwnd: HWND, message: WM_TIMER, wparam: 6, lparam: INNER as u32 });
        if memory.resume_pending() || memory.stopping() {
            return;
        }
        memory.log.push((0, ret, 0));
    }
    if func == TIMER && what == "sent" {
        user::call_wndproc(ctx, memory, WINDOW_PROC as u32, HWND, WM_USER, 0, 0);
        return;
    }
    let outcome = if fault {
        // The kernel's record and context, under the stack.
        let (record, context) = (sp - 0x1000, sp - 0x0F00 & !0xF);
        let mut regs = memory.regs.clone();
        (regs.rip, regs.gpr[4]) = (func + 0x15, sp);
        memory.write_bytes(record as u32, &context64::record(code, 0, func + 0x15, &[])).unwrap();
        ctx_write_at(memory, context, &regs, false);
        memory.regs.gpr[4] = record - 0x100;
        call(ctx, memory, "OTW_DispatchException64", &[record, context])
    } else {
        call(ctx, memory, "RaiseException", &[code.into(), noncontinuable.into(), 0, 0])
    };
    memory.exit = memory.exit.or(outcome.unwrap().exit_code);
}

fn run(case: &Case) -> Ran {
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.nt.vectored = vec![(1, WATCHER)];
        shared.unhandled_filter = TOP;
        shared.seh.timerproc_exceptions_pass = case.off;
        shared.last_error = MARK;
        shared.gui.windows.push(GuestWindow { hwnd: HWND, thread: 1, wndproc: WINDOW_PROC as u32, ..Default::default() });
    }
    let scope = |begin, end, handler: u64, jump: u64| CScope { begin, end, handler: (handler - BASE) as u32, jump: jump as u32 };
    let around = [scope(0x1010, 0x1020, FILTER, BLOCK - BASE)];
    let inside = [scope(0x2010, 0x2020, RAISING_FINALLY, 0), scope(0x2008, 0x2030, FINALLY, 0)];
    let mut memory = Nested { what: case.what, body: Some(body), bodies: vec![TIMER, INNER, WINDOW_PROC], ..Default::default() };
    x64_image_with(
        &mut memory,
        &[
            (0x1000, 0x1100, NESTED_HANDLER, if case.bare { &[] } else { &around }),
            (0x2000, 0x2100, NESTED_HANDLER, if case.what == "in_finally" { &inside } else { &inside[1..] }),
            (0x3000, 0x3100, NESTED_HANDLER, &[]),
            (0x4000, 0x4100, NESTED_HANDLER, &[]),
        ],
    );
    (memory.raiser, memory.raise) = (RAISING_FINALLY, Some(OWN2));
    memory.filters = vec![FILTER];
    memory.watchers = vec![WATCHER, TOP];
    memory.write_u64(MAIN_SP as u32 + 0x28, 0).unwrap();
    memory.write_u64(MAIN_SP as u32 - 8, BASE + 0x1015).unwrap();
    memory.regs.gpr[4] = MAIN_SP - 8;
    let (message, procedure) = if case.what == "window" { (WM_USER, 0) } else { (WM_TIMER, TIMER as u32) };
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let ret = user::dispatch_message(&ctx, &mut memory, GuestMessage { hwnd: HWND, message, wparam: 5, lparam: procedure });
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
    let caught = memory.resumed.take().map(|regs| {
        assert_eq!((regs.rip, regs.gpr[4]), (BLOCK, MAIN_SP));
        regs.gpr[0] as u32
    });
    assert!(memory.levels.is_empty() && ctx.shared.borrow().seh.guards.is_empty());
    let trail: String = memory
        .log
        .iter()
        .map(|&(func, code, flags)| match func {
            WATCHER => format!(" v:{code:08x}/{flags:x}"),
            TOP => format!(" u:{code:08x}"),
            FILTER => format!(" o:{code:08x}"),
            FINALLY | RAISING_FINALLY => " f".into(),
            0 => format!(" inner={code}"),
            other => panic!("{other:#x}"),
        })
        .collect();
    let error = ctx.shared.borrow().last_error;
    (line(case.what, caught.is_none().then_some(ret), caught.unwrap_or(0), true, error, &trail), memory.exit.unwrap_or(0))
}

#[test]
fn a_64_bit_timers_exceptions_end_at_dispatch_message_as_on_windows() {
    replay(X64, &mut run);
}

#[test]
fn an_unwind_to_a_frame_round_dispatch_message_goes_through_it() {
    // A longjmp out of a timer's procedure (timer2625.c longjmp: the
    // procedure's __finally runs, the program goes on where it jumped).
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;
    let mut memory = Nested::default();
    let finally = CScope { begin: 0x2010, end: 0x2020, handler: 0x8300, jump: 0 };
    x64_image_with(&mut memory, &[(0x1000, 0x1100, NESTED_HANDLER, &[]), (0x2000, 0x2100, NESTED_HANDLER, &[finally])]);
    // DispatchMessage, called at MAIN_SP - 8, called the procedure.
    let (level, sp) = (MAIN_SP - 8, MAIN_SP - 0x300);
    memory.write_u64(level as u32, BASE + 0x1015).unwrap();
    memory.write_u64(sp as u32 + 0x28, SENTINEL_BASE.into()).unwrap();
    memory.write_u64(sp as u32 - 8, BASE + 0x2015).unwrap();
    memory.regs.gpr[4] = sp - 8;
    memory.levels = vec![level];
    ctx.shared.borrow_mut().seh.guards.push((1, level));
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    call(&ctx, &mut memory, "RtlUnwindEx", &[MAIN_SP, BLOCK, 0, 7, 0, 0]).unwrap();
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
    assert_eq!(memory.ran, [(FINALLY, 0)]);
    let regs = memory.resumed.expect("on at the target");
    assert_eq!((regs.rip, regs.gpr[4], regs.gpr[0]), (BLOCK, MAIN_SP, 7));
}
