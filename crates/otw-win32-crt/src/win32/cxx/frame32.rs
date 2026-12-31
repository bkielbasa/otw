//! C++ `try`/`catch` of a 32-bit program: `__CxxFrameHandler`,
//! `__CxxFrameHandler2` and `__CxxFrameHandler3` (one function: what they
//! do differently is the FuncInfo's) and `_CxxThrowException`, from
//! MSVCRT.DLL and ucrtbase.dll (#2585).
//!
//! A function with a `try` or an object to destroy has a registration
//! { next, handler, state } under its EBP. The handler gets the
//! function's FuncInfo in EAX: { magic, number of states, unwind map
//! (each state's parent and destructor funclet), number of try blocks,
//! their map ({ low, high, catch-high state, number of catches, the
//! catches }) }, and at 0x20, with the magic 0x19930522, flags: 1 for
//! code compiled with /EHs (a structured exception is none of its), 4 for
//! a `noexcept` function.
//!
//! What Windows does, run by run (eh2551.cpp, ucrtbase.dll and
//! msvcrt.dll of Server 2025; scripts/windows-oracle/notes/eh2551.md):
//!
//! - `throw;` raises a record of no object and no ThrowInfo: the handlers
//!   take the exception whose catch block runs. With none, nobody catches
//!   it. Out of its block it is raised anew: the block's own objects are
//!   destroyed before anybody further out is asked (so before a catch's
//!   variable is filled there). The object dies with the last block that
//!   caught it.
//! - The catch's variable is filled first, then the frames within are
//!   unwound, then this one's objects of the `try` destroyed, then the
//!   catch block runs, then the exception's object is destroyed.
//! - An exception out of a catch block: the object of the one caught
//!   there is destroyed before the objects of the block are, unless it is
//!   that same exception going on (`throw;`).
//! - `__uncaught_exceptions` (and `*__processing_throw()`) counts an
//!   exception from when a catch is found until its block begins, and not
//!   while an object is destroyed as an exception leaves its catch block.
//! - `terminate`: an exception that finds no catch in a `noexcept`
//!   function (nothing is unwound); one out of a destructor an unwind
//!   runs; one out of the copy constructor of a catch's variable (which
//!   in ucrtbase.dll ends the program without `set_terminate`'s handler).
//!   `*__current_exception()` is that exception in the handler.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::ucrt::{self, cxx_helpers as helpers, cxx_helpers::Thrown, hooks::CrtProcessState};

#[cfg(test)]
mod tests;

const CXX_MAGIC_MIN: u32 = 0x1993_0520;
const CXX_MAGIC_MAX: u32 = 0x1993_0522;
/// FuncInfo's flags.
const FI_EHS: u32 = 1;
const FI_NOEXCEPT: u32 = 4;
/// A `catch (...)` compiled with /EHs: C++ exceptions only.
const HT_STD_DOTDOT: u32 = 0x40;
const STATUS_BREAKPOINT: u32 = 0x8000_0003;

/// The C++ exceptions of a 32-bit process's threads.
#[derive(Debug, Default)]
pub struct Cxx32 {
    /// The catch blocks running, oldest first.
    catches: Vec<Active>,
    /// The program's functions the handler runs and no exception may
    /// leave, oldest first.
    guards: Vec<Guard>,
    next_id: u64,
}

impl Cxx32 {
    pub fn clear(&mut self) {
        self.catches.clear();
        self.guards.clear();
    }

    fn innermost(&self, thread: u32) -> Option<&Active> {
        self.catches.iter().rev().find(|a| a.thread == thread)
    }

    /// Whether a catch block still runs with `object` in hand.
    fn holds(&self, thread: u32, object: u64) -> bool {
        self.catches.iter().any(|a| a.thread == thread && !a.left && a.thrown.object == object)
    }
}

/// A catch block running.
#[derive(Clone, Copy, Debug)]
struct Active {
    thread: u32,
    id: u64,
    /// The function's registration, and its try block's high and
    /// catch-high states.
    frame: u32,
    high: i32,
    catch_high: i32,
    /// The exception's record (the original one of a rethrow).
    record: u32,
    thrown: Thrown,
    /// An exception left the block: its object is dealt with.
    left: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Guard {
    thread: u32,
    id: u64,
    /// The stack pointer it was called at: the registrations above are
    /// the frames further out.
    sp: u32,
    /// The copy constructor of a catch's variable, not a destructor.
    copy: bool,
}

const NOTHING: Thrown = Thrown { object: 0, info: 0, base: 0 };

/// Call one of the program's functions that no exception may leave.
fn guarded(ctx: &ApiContext, memory: &mut dyn GuestMemory, copy: bool, call: impl FnOnce(&mut dyn GuestMemory)) {
    let (thread, sp) = (memory.current_thread(), memory.registers().map_or(0, |r| r.esp));
    let id = {
        let mut shared = ctx.shared.borrow_mut();
        let cxx = &mut shared.ext.get_mut::<CrtProcessState>().cxx32;
        cxx.next_id += 1;
        cxx.guards.push(Guard { thread, id: cxx.next_id, sp, copy });
        cxx.next_id
    };
    call(memory);
    ctx.shared.borrow_mut().ext.get_mut::<CrtProcessState>().cxx32.guards.retain(|g| g.id != id);
}

struct FuncInfo {
    max_state: i32,
    unwind_map: u32,
    try_count: u32,
    tries: u32,
    flags: u32,
}

fn func_info(memory: &mut dyn GuestMemory, at: u32) -> Option<FuncInfo> {
    let magic = rd(memory, at) & 0x1FFF_FFFF;
    (CXX_MAGIC_MIN..=CXX_MAGIC_MAX).contains(&magic).then(|| FuncInfo {
        max_state: rdi(memory, at + 4),
        unwind_map: rd(memory, at + 8),
        try_count: rd(memory, at + 12).min(256),
        tries: rd(memory, at + 16),
        flags: if magic == CXX_MAGIC_MAX { rd(memory, at + 0x20) } else { 0 },
    })
}

/// Run the destructors of a frame from its state down to `target`.
fn local_unwind(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, f: &FuncInfo, target: i32) {
    let mut state = rdi(memory, frame + 8);
    for _ in 0..=f.max_state.max(0) {
        if state == target || state < 0 || state >= f.max_state {
            break;
        }
        let entry = f.unwind_map + state as u32 * 8;
        let (next, action) = (rdi(memory, entry), rd(memory, entry + 4));
        // The state first: a destructor that raises does not run again.
        wr(memory, frame + 8, next as u32);
        if action != 0 {
            if trace() {
                eprintln!("[eh] unwind state {state} -> {next} via {action:#010x}");
            }
            guarded(ctx, memory, false, |memory| {
                memory.call_guest_ex(action, &[], Some(frame + 12), None);
            });
            if memory.resume_pending() || memory.stopping() {
                return;
            }
        }
        state = next;
    }
    wr(memory, frame + 8, target as u32);
}

/// An exception (`record`) leaves the thread's catch blocks of the
/// function at `frame` that `leaves` names, the innermost first: their
/// objects die, but for the one of the exception itself.
fn leave(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, record: u32, leaves: impl Fn(&Active) -> bool) {
    let thread = memory.current_thread();
    let going_on = match helpers::thrown(memory, u64::from(record)) {
        Some(t) if t.info == 0 => ctx.shared.borrow().ext.get::<CrtProcessState>().cxx32.innermost(thread).map(|a| a.thrown),
        other => other,
    };
    loop {
        let dying = {
            let mut shared = ctx.shared.borrow_mut();
            let Some(active) = shared.ext.get_mut::<CrtProcessState>().cxx32.catches.iter_mut().rev().find(|a| a.thread == thread && a.frame == frame && !a.left && leaves(a)) else {
                return;
            };
            active.left = true;
            active.thrown
        };
        let held = ctx.shared.borrow().ext.get::<CrtProcessState>().cxx32.holds(thread, dying.object);
        if dying.info == 0 || held || going_on.is_some_and(|t| t.object == dying.object) {
            continue;
        }
        let counted = helpers::processing(ctx, memory) > 0;
        if counted {
            helpers::count(ctx, memory, -1);
        }
        guarded(ctx, memory, false, |memory| {
            helpers::destroy(memory, &dying);
        });
        if memory.resume_pending() || memory.stopping() {
            return;
        }
        if counted {
            helpers::count(ctx, memory, 1);
        }
    }
}

/// `__CxxFrameHandler3(record, frame, context, dispatcher)` with the
/// function's FuncInfo in EAX.
pub fn frame_handler(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u32, frame: u32, context: u32, funcinfo: u32) -> ApiOutcome {
    let on = ApiOutcome::cdecl(CONTINUE_SEARCH);
    let Some(f) = func_info(memory, funcinfo) else { return on };
    if rd(memory, record + 4) & (EH_UNWINDING | EH_EXIT_UNWIND) != 0 {
        leave(ctx, memory, frame, record, |_| true);
        // (A structured exception's unwind runs no destructor of /EHs
        // code; 64-bit code's it does: eh2551.cpp, `sehthrough`.)
        let none_of_its = f.flags & FI_EHS != 0 && helpers::thrown(memory, u64::from(record)).is_none();
        if !memory.resume_pending() && !memory.stopping() && f.max_state > 0 && !none_of_its {
            local_unwind(ctx, memory, frame, &f, -1);
        }
        return on;
    }
    let first = helpers::thrown(memory, u64::from(record));
    let thread = memory.current_thread();
    // Out of a function of the program's the handler runs: the frames
    // further out are the ones being unwound.
    let escaped = ctx.shared.borrow().ext.get::<CrtProcessState>().cxx32.guards.iter().rev().find(|g| g.thread == thread && frame >= g.sp).copied();
    if first.is_some() {
        if let Some(guard) = escaped {
            return terminate(ctx, memory, record, context, Some(guard));
        }
    }
    // (`throw;` in this function's catch block: the tries in the block,
    // then the block is left, then the others.)
    let rethrown_in = ctx.shared.borrow().ext.get::<CrtProcessState>().cxx32.innermost(thread).copied().filter(|a| first.is_some_and(|t| t.info == 0) && a.frame == frame && !a.left);
    let mut found = false;
    if let Some(block) = &rethrown_in {
        found = search(ctx, memory, &f, record, frame, context, first, Some(block));
        if !found {
            helpers::count(ctx, memory, 1);
            global_unwind(memory, frame, record, context);
            if !memory.resume_pending() && !memory.stopping() {
                leave(ctx, memory, frame, record, |a| a.id == block.id);
                // To the first state that is not the block's.
                let mut around = rdi(memory, frame + 8);
                for _ in 0..=f.max_state.max(0) {
                    if around <= block.high || around > block.catch_high || around >= f.max_state {
                        break;
                    }
                    around = rdi(memory, f.unwind_map + around as u32 * 8);
                }
                local_unwind(ctx, memory, frame, &f, around);
            }
            helpers::count(ctx, memory, -1);
            if memory.resume_pending() || memory.stopping() {
                return on;
            }
        }
    }
    let found = found || search(ctx, memory, &f, record, frame, context, first, None);
    if found || first.is_none() || f.flags & FI_NOEXCEPT == 0 || memory.resume_pending() || memory.stopping() {
        return on;
    }
    terminate(ctx, memory, record, context, None)
}

/// A C++ exception goes where none may: the program ends.
fn terminate(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u32, context: u32, out_of: Option<Guard>) -> ApiOutcome {
    let on = ApiOutcome::cdecl(CONTINUE_SEARCH);
    if trace() {
        eprintln!("[eh] a C++ exception leaves {out_of:?} (none: a noexcept function): terminate()");
    }
    let msvcrt = ucrt::invalid::is_msvcrt(ctx, memory);
    match out_of {
        Some(Guard { copy: true, .. }) if !msvcrt => {
            eprintln!("[ucrt] an exception out of the copy constructor of a catch's variable: the program ends");
            return ApiOutcome { exit_code: Some(eh::STATUS_STACK_BUFFER_OVERRUN), ..on };
        }
        // (MSVCRT counts none there, the UCRT the one being unwound for.)
        Some(Guard { copy: false, .. }) if msvcrt => {
            let counted = helpers::processing(ctx, memory);
            helpers::count(ctx, memory, -counted);
        }
        _ => {}
    }
    let thread = memory.current_thread();
    let rethrown = helpers::thrown(memory, u64::from(record)).is_some_and(|t| t.info == 0);
    let handled = ctx.shared.borrow().ext.get::<CrtProcessState>().cxx32.innermost(thread).map(|a| a.record);
    let current = handled.filter(|_| rethrown).unwrap_or(record);
    let before = ucrt::exchange_current_exception(ctx, memory, current.into(), context.into());
    let ended = ucrt::call(ctx, memory, "terminate", &[]);
    ucrt::exchange_current_exception(ctx, memory, before.0, before.1);
    ended.map_or(on, |outcome| ApiOutcome { exit_code: outcome.exit_code, ..on })
}

/// The catch found.
struct Catching {
    low: i32,
    high: i32,
    catch_high: i32,
    handler: u32,
    record: u32,
    thrown: Thrown,
}

/// Look for a catch of this frame's (of the tries in the catch block
/// `within` alone, if given) and go there; whether there is one.
#[allow(clippy::too_many_arguments)]
fn search(ctx: &ApiContext, memory: &mut dyn GuestMemory, f: &FuncInfo, record: u32, frame: u32, context: u32, first: Option<Thrown>, within: Option<&Active>) -> bool {
    let (mut thrown, mut original) = (first, record);
    if first.is_some_and(|t| t.info == 0) {
        // `throw;`: the exception being handled.
        let thread = memory.current_thread();
        let Some(current) = ctx.shared.borrow().ext.get::<CrtProcessState>().cxx32.innermost(thread).copied() else {
            if trace() {
                eprintln!("[eh] a rethrow with no exception being handled");
            }
            return false;
        };
        original = current.record;
        thrown = Some(current.thrown).filter(|t| t.info != 0);
    }
    if thrown.is_none() && (f.flags & FI_EHS != 0 || rd(memory, original) == STATUS_BREAKPOINT) {
        return false;
    }
    let state = rdi(memory, frame + 8);
    for index in 0..f.try_count {
        let block = f.tries + index * 20;
        let (low, high) = (rdi(memory, block), rdi(memory, block + 4));
        if state < low || state > high || within.is_some_and(|a| low <= a.high || high > a.catch_high) {
            continue;
        }
        let (count, catches) = (rd(memory, block + 12).min(256), rd(memory, block + 16));
        for c in 0..count {
            let entry = catches + c * 16;
            let (flags, type_) = (rd(memory, entry), rd(memory, entry + 4));
            let ellipsis = type_ == 0 || rd(memory, type_ + 8) & 0xFF == 0;
            // The CatchableType it is caught as (none for `...`).
            let catchable = match &thrown {
                Some(_) if ellipsis => None,
                Some(thrown) => match helpers::matching(memory, thrown, type_.into(), flags) {
                    Some(catchable) => Some(catchable),
                    None => continue,
                },
                None if ellipsis && flags & HT_STD_DOTDOT == 0 => None,
                None => continue,
            };
            let (offset, handler) = (rdi(memory, entry + 8), rd(memory, entry + 12));
            if trace() {
                eprintln!("[eh] frame {frame:#010x}: catch of type {type_:#x} at {handler:#010x}, state {state} in try {low}..={high}");
            }
            if let (Some(catchable), Some(thrown), true) = (catchable, &thrown, offset != 0) {
                let variable = u64::from((frame + 12).wrapping_add_signed(offset));
                guarded(ctx, memory, true, |memory| helpers::fill(memory, variable, flags, catchable, thrown));
                if memory.resume_pending() || memory.stopping() {
                    return true;
                }
            }
            let catching =
                Catching { low, high, catch_high: rdi(memory, block + 8), handler, record: original, thrown: thrown.unwrap_or(NOTHING) };
            catch_it(ctx, memory, f, record, frame, context, &catching);
            return true;
        }
    }
    false
}

/// Unwind to this frame, run the catch block and go on after it.
fn catch_it(ctx: &ApiContext, memory: &mut dyn GuestMemory, f: &FuncInfo, record: u32, frame: u32, context: u32, c: &Catching) {
    let gone = |memory: &mut dyn GuestMemory| memory.resume_pending() || memory.stopping();
    helpers::count(ctx, memory, 1);
    global_unwind(memory, frame, record, context);
    if !gone(memory) {
        // Out of the catch blocks of this function's that the try block
        // is not in.
        leave(ctx, memory, frame, record, |a| !(c.low > a.high && c.high <= a.catch_high));
    }
    if !gone(memory) {
        local_unwind(ctx, memory, frame, f, c.low);
    }
    helpers::count(ctx, memory, -1);
    if gone(memory) {
        return;
    }
    wr(memory, frame + 8, (c.high + 1) as u32);
    let thread = memory.current_thread();
    let id = {
        let mut shared = ctx.shared.borrow_mut();
        let cxx = &mut shared.ext.get_mut::<CrtProcessState>().cxx32;
        cxx.next_id += 1;
        let (high, catch_high) = (c.high, c.catch_high);
        cxx.catches.push(Active { thread, id: cxx.next_id, frame, high, catch_high, record: c.record, thrown: c.thrown, left: false });
        cxx.next_id
    };
    // What `std::current_exception` reads in the catch block.
    let before = ucrt::exchange_current_exception(ctx, memory, c.record.into(), context.into());
    let ebp = frame + 12;
    let continuation = memory.call_guest_ex(c.handler, &[], Some(ebp), None);
    ucrt::exchange_current_exception(ctx, memory, before.0, before.1);
    ctx.shared.borrow_mut().ext.get_mut::<CrtProcessState>().cxx32.catches.retain(|a| a.id != id);
    if gone(memory) {
        // (It threw, and that was caught further out.)
        return;
    }
    let Some(continuation) = continuation else { return };
    // (Unless it was rethrown and caught inside a block that has it.)
    if !ctx.shared.borrow().ext.get::<CrtProcessState>().cxx32.holds(thread, c.thrown.object) {
        helpers::destroy(memory, &c.thrown);
    }
    if gone(memory) {
        return;
    }
    let tib = memory.current_tib();
    wr(memory, tib, frame);
    let resume = Resume { eip: continuation, esp: rd(memory, frame - 4), ebp, regs: None, eflags: None };
    if trace() {
        eprintln!("[eh] resume at {:#010x} esp={:#010x} ebp={ebp:#010x}", resume.eip, resume.esp);
    }
    memory.request_resume(resume);
}

/// `_CxxThrowException(object, throw_info)`: a null `throw_info` is
/// `throw;`.
pub fn throw(memory: &mut dyn GuestMemory, object: u32, info: u32) -> ApiOutcome {
    raise(memory, CXX_EXCEPTION, EH_NONCONTINUABLE, &[CXX_MAGIC_MIN, object, info], 2)
}
