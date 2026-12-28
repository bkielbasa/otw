//! `__CxxFrameHandler4` (#2551): the x64 C++ frame handler of code built
//! with /d2FH4, Visual Studio 2019's default and its successors'. NanaZip
//! takes it from ucrtbase.dll; most programs bring vcruntime140_1.dll,
//! whose handler is their own.
//!
//! It does what `__CxxFrameHandler3` does ([`super`]) from smaller
//! tables. Microsoft describes the first of them ("Making C++ Exception
//! Handling Smaller On x64", C++ Team Blog, 2019); the others are read as
//! the compiler wrote them for a program of OTW's own, whose listing
//! shows each byte beside its source (scripts/windows-oracle/eh2551.cpp,
//! notes/eh2551.md):
//!
//! - A number is 7, 14 or 21 bits long, in 1, 2 or 3 bytes, after a tag
//!   in its low bits: 0, 01, 011. (Longer ones were not seen: a table
//!   with one is not read.) The rest are plain bytes and 32-bit RVAs.
//! - FuncInfo4: a byte of flags, then only what they announce: the flags
//!   of a program transformed after linking (a number), the RVAs of the
//!   unwind map and the try block map, the RVA of the IP-to-state map
//!   (always), and for a catch funclet, which has a FuncInfo4 of its own,
//!   where its frame keeps the function's (a number).
//! - The unwind map: a count, then for each state a number, the distance
//!   back to its parent state's entry times 4 plus what to do: 0 nothing;
//!   1 destroy the object at an offset in the frame; 2 the one the
//!   pointer there points at (both: destructor RVA, offset); 3 call a
//!   funclet (RVA). A distance to before the first entry is state -1.
//! - The try block map: a count, then low, high and catch-high states and
//!   the RVA of the handlers: a count, then for each a byte of flags, its
//!   adjectives, TypeDescriptor RVA and variable's offset if announced,
//!   its funclet's RVA and up to two addresses to go on at. The funclet
//!   answers which (0 or 1), or, when none is listed, the address itself.
//! - The IP-to-state map: a count, then the distance from the last
//!   address (at first the function's start) and the state plus 1. A
//!   function in pieces has a list of pieces instead, each with its start
//!   and its map.
//!
//! A `noexcept` function an exception would leave ends the program
//! (`std::terminate`). It is ended where the search for a catch meets it,
//! before any frame is unwound: the compiler writes no destructors for
//! such a frame. So does one that leaves a destructor an unwind runs, as
//! C++ asks. A structured exception goes on past both (what Windows does
//! with one was not measured).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[cfg(test)]
mod tests;

/// FuncInfo4's flags.
const FUNC_CATCH: u8 = 1;
const FUNC_PIECES: u8 = 2;
const FUNC_TRANSFORMED: u8 = 4;
const FUNC_UNWINDS: u8 = 8;
const FUNC_TRIES: u8 = 0x10;
const FUNC_EHS: u8 = 0x20;
const FUNC_NOEXCEPT: u8 = 0x40;

/// A handler's flags. Bits 4 and 5: how many addresses to go on at.
const CATCH_ADJECTIVES: u8 = 1;
const CATCH_TYPE: u8 = 2;
const CATCH_OBJECT: u8 = 4;
/// Those addresses are RVAs, not distances from the function's start.
const CATCH_RVAS: u8 = 8;

/// The most entries read of one map.
const MOST: u32 = 1 << 16;

/// The tables, read in order. `None` from a method: not a table OTW knows.
struct Reader {
    at: u64,
}

impl Reader {
    fn byte(&mut self, memory: &mut dyn GuestMemory) -> u8 {
        self.at += 1;
        rd8(memory, self.at - 1)
    }

    fn rva(&mut self, memory: &mut dyn GuestMemory) -> u32 {
        self.at += 4;
        rd32(memory, self.at - 4)
    }

    fn number(&mut self, memory: &mut dyn GuestMemory) -> Option<u32> {
        let first = rd8(memory, self.at);
        let size = match first & 7 {
            tag if tag & 1 == 0 => 1,
            tag if tag & 3 == 1 => 2,
            3 => 3,
            _ => return None,
        };
        let bytes = rd_bytes(memory, self.at, size)?;
        self.at += size as u64;
        Some(bytes.iter().rev().fold(0, |value, &byte| value << 8 | u32::from(byte)) >> size)
    }

    fn count(&mut self, memory: &mut dyn GuestMemory) -> Option<u32> {
        self.number(memory).filter(|&count| count <= MOST)
    }
}

/// What unwinding a state does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Nothing,
    /// The destructor's RVA and the object's offset in the frame.
    Object(u32, u32),
    /// The same, of an object the pointer there points at.
    Pointed(u32, u32),
    /// A funclet's RVA.
    Funclet(u32),
}

struct Tables {
    info: FuncInfo,
    flags: u8,
    /// For a catch funclet: where its frame keeps the function's.
    frame: u32,
    /// Each state's parent and action.
    unwinds: Vec<(i32, Action)>,
    /// The state at the address asked for.
    state: i32,
}

/// The function's first address (an RVA): a piece of one has an entry
/// that leads to the whole function's.
fn function_start(memory: &mut dyn GuestMemory, base: u64, entry: u64) -> u32 {
    let mut function = entry;
    for _ in 0..32 {
        let unwind = base + u64::from(rd32(memory, function + 8));
        if u32::from(rd8(memory, unwind) >> 3) & UNW_FLAG_CHAININFO == 0 {
            break;
        }
        function = unwind + 4 + (u64::from(rd8(memory, unwind + 2)) + 1) / 2 * 4;
    }
    rd32(memory, function)
}

fn unwind_map(memory: &mut dyn GuestMemory, at: u64) -> Option<Vec<(i32, Action)>> {
    let mut r = Reader { at };
    let count = r.count(memory)?;
    let first = r.at;
    let mut starts: Vec<u64> = Vec::new();
    let mut unwinds = Vec::new();
    for _ in 0..count {
        let start = r.at;
        let head = r.number(memory)?;
        let parent = start.wrapping_sub(u64::from(head >> 2));
        let parent = if parent < first { -1 } else { starts.binary_search(&parent).ok()? as i32 };
        let action = match head & 3 {
            0 => Action::Nothing,
            1 => Action::Object(r.rva(memory), r.number(memory)?),
            2 => Action::Pointed(r.rva(memory), r.number(memory)?),
            _ => Action::Funclet(r.rva(memory)),
        };
        starts.push(start);
        unwinds.push((parent, action));
    }
    Some(unwinds)
}

fn handlers(memory: &mut dyn GuestMemory, base: u64, start: u32, at: u64) -> Option<Vec<Handler>> {
    let mut r = Reader { at };
    let mut found = Vec::new();
    for _ in 0..r.count(memory)? {
        let flags = r.byte(memory);
        if flags >> 4 > 2 {
            return None;
        }
        let adjectives = if flags & CATCH_ADJECTIVES != 0 { r.number(memory)? } else { 0 };
        let type_desc = if flags & CATCH_TYPE != 0 { base + u64::from(r.rva(memory)) } else { 0 };
        let catch_obj = if flags & CATCH_OBJECT != 0 { r.number(memory)? as i32 } else { 0 };
        let handler = r.rva(memory);
        let mut continuations = [0; 2];
        for at in continuations.iter_mut().take(usize::from(flags >> 4)) {
            let rva = if flags & CATCH_RVAS != 0 { r.rva(memory) } else { start.wrapping_add(r.number(memory)?) };
            *at = base + u64::from(rva);
        }
        found.push(Handler { adjectives, type_desc, catch_obj, handler, frame: 0, continuations });
    }
    Some(found)
}

fn try_map(memory: &mut dyn GuestMemory, base: u64, start: u32, at: u64) -> Option<Vec<TryBlock>> {
    let mut r = Reader { at };
    let mut tries = Vec::new();
    for _ in 0..r.count(memory)? {
        let mut state = || r.number(memory).map(|state| state as i32);
        let (low, high, catch_high) = (state()?, state()?, state()?);
        let list = base + u64::from(r.rva(memory));
        tries.push(TryBlock { low, high, catch_high, catches: handlers(memory, base, start, list)? });
    }
    Some(tries)
}

/// The state at `pc` (an RVA) by the map at `at`, whose distances are
/// from `start`: its last entry at or before it.
fn state_by(memory: &mut dyn GuestMemory, at: u64, start: u32, pc: u32) -> Option<i32> {
    let mut r = Reader { at };
    let (mut address, mut state) = (start, -1);
    for _ in 0..r.count(memory)? {
        address = address.wrapping_add(r.number(memory)?);
        let next = r.number(memory)? as i32 - 1;
        if address > pc {
            break;
        }
        state = next;
    }
    Some(state)
}

/// The function's tables from the FuncInfo4 at `at`: `start` is the
/// function's first address, `pc` the one asked for (RVAs).
fn read(memory: &mut dyn GuestMemory, base: u64, at: u64, start: u32, pc: u32) -> Option<Tables> {
    let mut r = Reader { at };
    let flags = r.byte(memory);
    if flags & FUNC_TRANSFORMED != 0 {
        r.number(memory)?;
    }
    let unwinds = if flags & FUNC_UNWINDS != 0 {
        let map = base + u64::from(r.rva(memory));
        unwind_map(memory, map)?
    } else {
        Vec::new()
    };
    let tries = if flags & FUNC_TRIES != 0 {
        let map = base + u64::from(r.rva(memory));
        try_map(memory, base, start, map)?
    } else {
        Vec::new()
    };
    let map = base + u64::from(r.rva(memory));
    let frame = if flags & FUNC_CATCH != 0 { r.number(memory)? } else { 0 };
    let state = if flags & FUNC_PIECES != 0 {
        let mut pieces = Reader { at: map };
        let mut own = None;
        for _ in 0..pieces.count(memory)? {
            let (piece, map) = (pieces.rva(memory), pieces.rva(memory));
            if piece <= pc && own.is_none_or(|(before, _)| before <= piece) {
                own = Some((piece, map));
            }
        }
        match own {
            Some((piece, map)) => state_by(memory, base + u64::from(map), piece, pc)?,
            None => -1,
        }
    } else {
        state_by(memory, map, start, pc)?
    };
    let info = FuncInfo {
        at,
        max_state: unwinds.len() as i32,
        unwind_map: 0,
        tries,
        ip_map: 0,
        ip_count: 0,
        ehs: flags & FUNC_EHS != 0,
        compressed: true,
    };
    Some(Tables { info, flags, frame, unwinds, state })
}

/// `__CxxFrameHandler4(record, frame, context, dispatcher_context)`.
pub(super) fn frame_handler(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, frame: u64, context: u64, dc: u64, count: usize) -> ApiOutcome {
    let on = ApiOutcome::wide(CONTINUE_SEARCH, count);
    if memory.is_arm64() {
        eprintln!("[eh64] __CxxFrameHandler4: an ARM64 frame, not handled");
        return on;
    }
    let (control_pc, base, entry, data) = (rd64(memory, dc), rd64(memory, dc + 8), rd64(memory, dc + 0x10), rd64(memory, dc + 0x38));
    let at = base + u64::from(rd32(memory, data));
    let start = function_start(memory, base, entry);
    let Some(tables) = read(memory, base, at, start, control_pc.wrapping_sub(base) as u32) else {
        eprintln!("[eh64] __CxxFrameHandler4: the tables at {at:#x} are not understood; searching on");
        return on;
    };
    let f = &tables.info;
    let establisher = if tables.flags & FUNC_CATCH != 0 { rd64(memory, frame + u64::from(tables.frame)) } else { frame };
    // A try block of this frame's whose catch block is running, deeper:
    // the frame is at the try's state, its locals of the try gone.
    let thread = memory.current_thread();
    let active = {
        let shared = ctx.shared.borrow();
        let mut catches = shared.seh.cxx.catches.iter().rev();
        catches.find(|a| a.thread == thread && a.establisher == establisher && a.func == at && a.try_index < f.tries.len()).map(|a| a.try_index)
    };
    let state = active.map_or(tables.state, |index| f.tries[index].low);
    let flags = rd32(memory, record + 4);
    if flags & (EH_UNWINDING | EH_EXIT_UNWIND) != 0 {
        let handler = base + u64::from(start);
        unwinding(ctx, memory, &tables, base, establisher, state, handler, record, flags);
        return on;
    }
    // Out of a destructor an unwind runs: the frames further out are the
    // ones being unwound.
    let escaped = ctx.shared.borrow().seh.cxx.destructors.iter().any(|&(t, sp)| t == thread && frame >= sp);
    let cxx = thrown(memory, record);
    if !(escaped && cxx.is_some()) {
        let view = View { establisher, funclet: None, state, active };
        let caught = search(ctx, memory, f, base, &view, record, frame, context, dc);
        if caught || tables.flags & FUNC_NOEXCEPT == 0 || memory.resume_pending() || memory.stopping() {
            return on;
        }
    }
    let Some(cxx) = cxx else { return on };
    if trace() {
        let what = if escaped { "a destructor run by an unwind, to" } else { "the noexcept" };
        eprintln!("[eh64] a C++ exception leaves {what} function at {:#x}: terminate()", base + u64::from(start));
    }
    // The handler `set_terminate` set may ask for the exception: for
    // `throw;` the one being handled.
    let handled = ctx.shared.borrow().seh.cxx.catches.iter().rev().find(|a| a.thread == thread).map(|a| a.record);
    let current = handled.filter(|_| cxx.info == 0).unwrap_or(record);
    let (before, before_context) = crate::win32::ucrt::exchange_current_exception(ctx, memory, current, context);
    let ended = crate::win32::ucrt::call(ctx, memory, "terminate", &[]);
    crate::win32::ucrt::exchange_current_exception(ctx, memory, before, before_context);
    ended.map_or(on, |outcome| ApiOutcome { exit_code: outcome.exit_code, ..on })
}

#[allow(clippy::too_many_arguments)]
fn unwinding(ctx: &ApiContext, memory: &mut dyn GuestMemory, tables: &Tables, base: u64, establisher: u64, state: i32, handler: u64, record: u64, flags: u32) {
    let p = |memory: &mut dyn GuestMemory, i: u64| rd64(memory, record + 0x20 + i * 8);
    let callback = ctx.shared.borrow().seh.cxx.callback.map(u64::from);
    let ours = rd32(memory, record) == STATUS_UNWIND_CONSOLIDATE
        && rd32(memory, record + 0x18) >= param::COUNT
        && callback.is_some_and(|c| c == p(memory, param::CALLBACK));
    let target = flags & EH_TARGET_UNWIND != 0;
    let to = if target && ours { p(memory, param::TARGET_STATE) as i32 } else { -1 };
    let mut state = state;
    // (A state's parent is always before it: this ends.)
    while state != to {
        let Some(&(parent, action)) = usize::try_from(state).ok().and_then(|state| tables.unwinds.get(state)) else { break };
        if trace() {
            eprintln!("[eh64] C++ unwind state {state} -> {parent}: {action:x?}");
        }
        let object = |offset: u32| establisher + u64::from(offset);
        let (function, args) = match action {
            Action::Nothing => (0, vec![]),
            Action::Object(destructor, offset) => (destructor, vec![object(offset)]),
            Action::Pointed(destructor, offset) => (destructor, vec![rd64(memory, object(offset))]),
            Action::Funclet(funclet) => (funclet, vec![0, establisher]),
        };
        if function != 0 {
            let sp = memory.full_registers().unwrap_or_default().gpr[4];
            let thread = memory.current_thread();
            ctx.shared.borrow_mut().seh.cxx.destructors.push((thread, sp));
            memory.call_guest_at(base + u64::from(function), &args);
            // (Other threads' may have come and gone since.)
            let destructors = &mut ctx.shared.borrow_mut().seh.cxx.destructors;
            if let Some(own) = destructors.iter().rposition(|&d| d == (thread, sp)) {
                destructors.remove(own);
            }
        }
        if memory.resume_pending() || memory.stopping() {
            return;
        }
        state = parent;
    }
    if target || tables.flags & FUNC_CATCH == 0 {
        return;
    }
    let leaving = if ours { p(memory, param::OBJECT) } else { 0 };
    // (Catch blocks of the same code are one funclet: the innermost whose
    // object lives is the one this frame is.)
    left_catch(ctx, memory, leaving, |a| a.establisher == establisher && a.handler == handler && !a.destroyed);
}
