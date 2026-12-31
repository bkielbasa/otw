//! C++ exceptions of a 64-bit program linked against the system's MSVCRT
//! (7-Zip's 7zG.exe, 7zFM.exe, #2030): `_CxxThrowException` and the x64
//! frame handler `__CxxFrameHandler` (`__CxxFrameHandler2`,
//! `__CxxFrameHandler3`: one table format, FuncInfo magic 0x19930520 to
//! 0x19930522), with `__uncaught_exception` and `_is_exception_typeof`
//! (`__DestructExceptionObject` is `ucrt::cxx_helpers`', #2386). A program built against vcruntime140.dll
//! brings its own copy of all this; one built against msvcrt.dll does not.
//!
//! A throw is RaiseException(0xE06D7363, EXCEPTION_NONCONTINUABLE,
//! {0x19930520, object, ThrowInfo, the ThrowInfo's image base}). The x64
//! tables are RVAs: FuncInfo (from the handler data) lists the function's
//! unwind map (each state's parent state and destructor funclet), its try
//! blocks (state ranges, each with its catch handlers) and its IP-to-state
//! map (the state at each code address). The handler finds the frame's
//! state from DispatcherContext.ControlPc, picks the first catch of a try
//! block covering it whose type the thrown object's catchable types name,
//! fills the catch's variable, then calls RtlUnwindEx with a
//! STATUS_UNWIND_CONSOLIDATE record: the frames between run their
//! destructors, this frame its own down to the try's state, and the
//! consolidation callback (`OTW_CxxCallCatchBlock64`, a thunk) runs the
//! catch funclet, destroys the object and returns where to go on.
//!
//! Catch funclets have function table entries of their own with this
//! handler and the parent's FuncInfo: a funclet is known by its entry's
//! begin address being a catch handler's, and the parent's frame is read
//! where the funclet saved it (HandlerType.dispFrame). While a catch block
//! runs, a walk from inside it goes from the funclet straight to the
//! parent's frame at the address that threw (the consolidation's target):
//! the catches running are kept here per thread ([`Active`]), so that the
//! parent's frame counts as being in that try's catch, outside the try
//! (its locals of the try already destroyed), and a rethrow (`throw;`,
//! ThrowInfo 0) finds the object being handled.
//!
//! `__CxxFrameHandler4`, the handler of code Visual Studio 2019 and later
//! compile (#2551), reads other tables ([`compressed`]) and shares the
//! rest.
//!
//! x64 only: an ARM64 program's handler calls go on searching.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// `__CxxFrameHandler4` (#2551).
mod compressed;

const CXX_EXCEPTION: u32 = 0xE06D_7363;
const MAGIC: u32 = 0x1993_0520;
const MAGIC_LAST: u32 = 0x1993_0522;
/// The consolidation callback that runs a catch block (a KERNEL32 thunk
/// of OTW's own).
pub(super) const CATCH_BLOCK: &str = "OTW_CxxCallCatchBlock64";
/// `_is_exception_typeof(const type_info &, EXCEPTION_POINTERS *)`, as the
/// x64 MSVCRT exports it.
pub(super) const IS_EXCEPTION_TYPEOF: &str = "?_is_exception_typeof@@YAHAEBVtype_info@@PEAU_EXCEPTION_POINTERS@@@Z";
const STATUS_BREAKPOINT: u32 = 0x8000_0003;
const CONTINUE_SEARCH: u64 = 1;

/// HandlerType adjectives.
const HT_CONST: u32 = 1;
const HT_VOLATILE: u32 = 2;
const HT_UNALIGNED: u32 = 4;
const HT_REFERENCE: u32 = 8;
/// A `catch (...)` compiled with /EHs: C++ exceptions only.
const HT_STD_DOTDOT: u32 = 0x40;
/// CatchableType properties.
const CT_SIMPLE: u32 = 1;
const CT_BY_REFERENCE_ONLY: u32 = 2;
const CT_VIRTUAL_BASE: u32 = 4;
/// FuncInfo EHFlags (magic 0x19930522): compiled with /EHs, no catching
/// of structured exceptions.
const FI_EHS: u32 = 1;
/// The function is `noexcept`.
const FI_NOEXCEPT: u32 = 4;

/// The consolidation record's parameters: Windows' first ones (callback,
/// frame, handler, target state, context, dispatcher context, record),
/// then OTW's.
mod param {
    pub const CALLBACK: u64 = 0;
    pub const ESTABLISHER: u64 = 1;
    pub const HANDLER: u64 = 2;
    pub const TARGET_STATE: u64 = 3;
    pub const CONTEXT: u64 = 4;
    pub const RECORD: u64 = 6;
    pub const OBJECT: u64 = 7;
    pub const INFO: u64 = 8;
    pub const BASE: u64 = 9;
    pub const FUNC: u64 = 10;
    pub const TRY: u64 = 11;
    pub const ID: u64 = 12;
    pub const COUNT: u32 = 13;
    /// `__CxxFrameHandler4`'s records have two more: the addresses the
    /// catch block's answers 0 and 1 stand for (0: none).
    pub const CONTINUATIONS: u64 = 13;
    pub const COUNT_COMPRESSED: u32 = 15;
}

/// The C++ exceptions of a process's threads (`seh64::State::cxx`).
#[derive(Debug, Default)]
pub struct Cxx {
    /// The catch blocks running, oldest first.
    pub(super) catches: Vec<Active>,
    /// Unwinds to a catch under way (thread, id): `__uncaught_exception`
    /// is true in them until the catch block begins.
    pub(super) unwinding: Vec<(u32, u64)>,
    /// The destructors the unwinds are running, oldest first (thread, the
    /// stack pointer they were called at).
    pub(super) destructors: Vec<(u32, u64)>,
    /// The copy constructors of catch variables running, likewise.
    copies: Vec<(u32, u64)>,
    next_id: u64,
    /// `OTW_CxxCallCatchBlock64`'s thunk.
    callback: Option<u32>,
}

/// A catch block running.
#[derive(Clone, Copy, Debug)]
pub(super) struct Active {
    thread: u32,
    id: u64,
    /// The function's frame (the parent's, for a catch inside a catch).
    establisher: u64,
    /// Its FuncInfo, and the try block whose catch this is.
    func: u64,
    try_index: usize,
    /// The catch funclet.
    handler: u64,
    thrown: Thrown,
    /// The original record (a rethrow of a structured exception raises it again).
    record: u64,
    /// Its object was destroyed as an exception left the catch block.
    destroyed: bool,
    /// The same exception left it (`throw;`): the object is another's now.
    left: bool,
    /// The block's own objects were destroyed as `throw;` left it
    /// ([`leave_block`]).
    emptied: bool,
}

/// What a C++ exception carries: the object, its ThrowInfo and the image
/// base its RVAs are from (all 0: a structured exception caught by `...`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Thrown {
    object: u64,
    info: u64,
    base: u64,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__uncaught_exception" | "__uncaught_exceptions" => 0,
        "??1type_info@@UEAA@XZ" => 1,
        "_CxxThrowException" | IS_EXCEPTION_TYPEOF => 2,
        "__CxxFrameHandler" | "__CxxFrameHandler2" | "__CxxFrameHandler3" | "__CxxFrameHandler4" => 4,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    match name {
        "_CxxThrowException" => Some(throw(ctx, memory, arg(0), arg(1), count)),
        "__CxxFrameHandler" | "__CxxFrameHandler2" | "__CxxFrameHandler3" => Some(frame_handler(ctx, memory, arg(0), arg(1), arg(2), arg(3), count)),
        "__CxxFrameHandler4" => Some(compressed::frame_handler(ctx, memory, arg(0), arg(1), arg(2), arg(3), count)),
        "__uncaught_exception" => {
            let thread = memory.current_thread();
            ok(u64::from(ctx.shared.borrow().seh.cxx.unwinding.iter().any(|&(t, _)| t == thread)))
        }
        // `std::uncaught_exceptions()`: how many, a destructor of one
        // unwind having thrown another it catches itself (#2551).
        "__uncaught_exceptions" => {
            let thread = memory.current_thread();
            ok(ctx.shared.borrow().seh.cxx.unwinding.iter().filter(|&&(t, _)| t == thread).count() as u64)
        }
        IS_EXCEPTION_TYPEOF => ok(u64::from(is_exception_typeof(memory, arg(0), arg(1)))),
        // The undecorated name type_info::name caches is never made here.
        "??1type_info@@UEAA@XZ" => ok(0),
        _ => None,
    }
}

/// `_CxxThrowException(object, throw_info)`: raised from KERNELBASE as
/// RaiseException raises, called from the program. A null ThrowInfo is a
/// rethrow (`throw;`): the handlers take the exception being handled.
fn throw(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, info: u64, count: usize) -> ApiOutcome {
    let base = if info == 0 { 0 } else { module_of(ctx, memory, info).map_or(0, |(base, _)| u64::from(base)) };
    if trace() {
        let what = if info == 0 { "a rethrow".to_string() } else { thrown_types(memory, info, base).join(", ") };
        eprintln!("[eh64] _CxxThrowException {object:#x} {info:#x}: {what}");
    }
    let regs = raised_in_kernelbase(memory);
    let flags = EH_NONCONTINUABLE | EH_SOFTWARE_ORIGINATE;
    raise_with(ctx, memory, CXX_EXCEPTION, flags, &[u64::from(MAGIC), object, info, base], &regs, count)
}

/// The C++ exception of a record (with a ThrowInfo of 0 for a rethrow).
fn thrown(memory: &mut dyn GuestMemory, record: u64) -> Option<Thrown> {
    if record == 0 || rd32(memory, record) != CXX_EXCEPTION || rd32(memory, record + 0x18) < 3 {
        return None;
    }
    let p = |memory: &mut dyn GuestMemory, i: u64| rd64(memory, record + 0x20 + i * 8);
    if !(MAGIC..=MAGIC_LAST).contains(&(p(memory, 0) as u32)) {
        return None;
    }
    let base = if rd32(memory, record + 0x18) >= 4 { p(memory, 3) } else { 0 };
    Some(Thrown { object: p(memory, 1), info: p(memory, 2), base })
}

/// The thrown object dies: its ThrowInfo's destructor, if any.
fn destroy(memory: &mut dyn GuestMemory, thrown: &Thrown) {
    if thrown.object == 0 || thrown.info == 0 {
        return;
    }
    let destructor = rd32(memory, thrown.info + 4);
    if destructor != 0 {
        memory.call_guest_at(thrown.base + u64::from(destructor), &[thrown.object]);
    }
}

/// A TypeDescriptor's (or type_info's) decorated name.
fn type_name(memory: &mut dyn GuestMemory, descriptor: u64) -> Vec<u8> {
    let mut name = Vec::new();
    for i in 0..512 {
        let byte = rd8(memory, descriptor + 16 + i);
        if byte == 0 {
            break;
        }
        name.push(byte);
    }
    name
}

/// The catchable types of a thrown object: (CatchableType, its TypeDescriptor).
fn catchables(memory: &mut dyn GuestMemory, thrown: &Thrown) -> Vec<(u64, u64)> {
    let rva = rd32(memory, thrown.info + 12);
    if thrown.info == 0 || rva == 0 {
        return Vec::new();
    }
    let array = thrown.base + u64::from(rva);
    let count = rd32(memory, array).min(64);
    (0..u64::from(count))
        .map(|i| {
            let catchable = thrown.base + u64::from(rd32(memory, array + 4 + i * 4));
            (catchable, thrown.base + u64::from(rd32(memory, catchable + 4)))
        })
        .collect()
}

/// `_is_exception_typeof(type, pointers)`: whether the C++ exception
/// there may be caught as `type`.
fn is_exception_typeof(memory: &mut dyn GuestMemory, type_info: u64, pointers: u64) -> bool {
    let record = rd64(memory, pointers);
    let Some(thrown) = thrown(memory, record).filter(|t| t.info != 0) else { return false };
    let wanted = type_name(memory, type_info);
    catchables(memory, &thrown).into_iter().any(|(_, descriptor)| descriptor == type_info || type_name(memory, descriptor) == wanted)
}

// ── The tables ───────────────────────────────────────────────────────────

struct FuncInfo {
    at: u64,
    max_state: i32,
    unwind_map: u64,
    tries: Vec<TryBlock>,
    ip_map: u64,
    ip_count: u32,
    ehs: bool,
    noexcept: bool,
    /// Read from `__CxxFrameHandler4`'s tables: the maps above are not
    /// used, and a catch block answers 0 or 1 ([`Handler::continuations`]).
    compressed: bool,
}

struct TryBlock {
    low: i32,
    high: i32,
    catch_high: i32,
    catches: Vec<Handler>,
}

#[derive(Clone, Copy)]
struct Handler {
    adjectives: u32,
    /// Its TypeDescriptor (0: `...`).
    type_desc: u64,
    /// Where its variable is, from the function's frame (0: none).
    catch_obj: i32,
    /// The funclet's RVA.
    handler: u32,
    /// Where the funclet keeps the function's frame, from its own.
    frame: u32,
    /// Where the function goes on after a funclet that answers 0 or 1
    /// (0: the funclet answers the address).
    continuations: [u64; 2],
}

fn func_info(memory: &mut dyn GuestMemory, base: u64, at: u64) -> Option<FuncInfo> {
    let magic = rd32(memory, at) & 0x1FFF_FFFF;
    if !(MAGIC..=MAGIC_LAST).contains(&magic) {
        return None;
    }
    let rel = |rva: u32| if rva == 0 { 0 } else { base + u64::from(rva) };
    let try_count = rd32(memory, at + 12).min(1024);
    let tries_at = rel(rd32(memory, at + 16));
    let mut tries = Vec::new();
    for i in 0..u64::from(try_count) {
        let entry = tries_at + i * 20;
        let handlers = rel(rd32(memory, entry + 16));
        let mut catches = Vec::new();
        for j in 0..u64::from(rd32(memory, entry + 12).min(256)) {
            let h = handlers + j * 20;
            catches.push(Handler {
                adjectives: rd32(memory, h),
                type_desc: rel(rd32(memory, h + 4)),
                catch_obj: rd32(memory, h + 8) as i32,
                handler: rd32(memory, h + 12),
                frame: rd32(memory, h + 16),
                continuations: [0, 0],
            });
        }
        tries.push(TryBlock {
            low: rd32(memory, entry) as i32,
            high: rd32(memory, entry + 4) as i32,
            catch_high: rd32(memory, entry + 8) as i32,
            catches,
        });
    }
    Some(FuncInfo {
        at,
        max_state: rd32(memory, at + 4) as i32,
        unwind_map: rel(rd32(memory, at + 8)),
        tries,
        ip_count: rd32(memory, at + 20).min(1 << 16),
        ip_map: rel(rd32(memory, at + 24)),
        ehs: magic >= MAGIC_LAST && rd32(memory, at + 36) & FI_EHS != 0,
        noexcept: magic >= MAGIC_LAST && rd32(memory, at + 36) & FI_NOEXCEPT != 0,
        compressed: false,
    })
}

/// The state at `pc`: the IP-to-state map's last entry at or before it.
fn state_at(memory: &mut dyn GuestMemory, f: &FuncInfo, base: u64, pc: u64) -> i32 {
    let rva = pc.wrapping_sub(base);
    let mut state = -1;
    for i in 0..u64::from(f.ip_count) {
        let entry = f.ip_map + i * 8;
        if u64::from(rd32(memory, entry)) > rva {
            break;
        }
        state = rd32(memory, entry + 4) as i32;
    }
    state
}

/// The try block whose catch range holds try block `index` (innermost).
fn owner(f: &FuncInfo, index: usize) -> Option<usize> {
    let inner = &f.tries[index];
    f.tries
        .iter()
        .enumerate()
        .filter(|(_, t)| t.high < inner.low && inner.high <= t.catch_high)
        .max_by_key(|(_, t)| t.high)
        .map(|(i, _)| i)
}

/// One frame as the handler sees it.
struct View {
    /// The function's frame (for a catch funclet, the parent's).
    establisher: u64,
    /// For a catch funclet: the try block whose catch it is.
    funclet: Option<usize>,
    state: i32,
    /// A try block of this frame's whose catch block is running, deeper.
    active: Option<usize>,
}

fn view(ctx: &ApiContext, memory: &mut dyn GuestMemory, f: &FuncInfo, base: u64, dc: u64, frame: u64) -> View {
    let entry = rd64(memory, dc + 0x10);
    let begin = rd32(memory, entry);
    let mut establisher = frame;
    let mut funclet = None;
    'found: for (index, t) in f.tries.iter().enumerate() {
        for h in &t.catches {
            if h.handler != 0 && h.handler == begin {
                establisher = rd64(memory, frame + u64::from(h.frame));
                funclet = Some(index);
                break 'found;
            }
        }
    }
    let thread = memory.current_thread();
    let active = ctx
        .shared
        .borrow()
        .seh
        .cxx
        .catches
        .iter()
        .rev()
        .find(|a| a.thread == thread && a.establisher == establisher && a.func == f.at && a.try_index < f.tries.len() && owner(f, a.try_index) == funclet)
        .map(|a| a.try_index);
    // Inside a catch of its: its try's locals are gone, it is at the try's state.
    let control_pc = rd64(memory, dc);
    let state = match active {
        Some(index) => f.tries[index].low,
        None => state_at(memory, f, base, control_pc),
    };
    View { establisher, funclet, state, active }
}

// ── The handler ──────────────────────────────────────────────────────────

/// `__CxxFrameHandler3(record, frame, context, dispatcher_context)`.
fn frame_handler(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, frame: u64, context: u64, dc: u64, count: usize) -> ApiOutcome {
    let on = ApiOutcome::wide(CONTINUE_SEARCH, count);
    if memory.is_arm64() {
        if trace() {
            eprintln!("[eh64] __CxxFrameHandler: an ARM64 frame, not handled");
        }
        return on;
    }
    let base = rd64(memory, dc + 8);
    let data = rd64(memory, dc + 0x38);
    let at = base + u64::from(rd32(memory, data));
    let Some(f) = func_info(memory, base, at) else { return on };
    let view = view(ctx, memory, &f, base, dc, frame);
    let flags = rd32(memory, record + 4);
    if flags & (EH_UNWINDING | EH_EXIT_UNWIND) != 0 {
        unwinding(ctx, memory, &f, base, &view, record, flags);
        return on;
    }
    if let Some(ended) = escaped(ctx, memory, record, frame, context, count) {
        return ended;
    }
    if search(ctx, memory, &f, base, &view, record, frame, context, dc) || memory.resume_pending() || memory.stopping() {
        return on;
    }
    if let Some(region) = view.funclet {
        let block = |a: &Active| a.establisher == view.establisher && a.func == f.at && a.try_index == region;
        let floor = f.tries[region].high;
        leave_block(ctx, memory, record, context, dc, block, |memory| unwind_to(ctx, memory, &f, base, view.establisher, view.state, floor, floor));
    }
    if !f.noexcept || memory.resume_pending() || memory.stopping() {
        return on;
    }
    left_noexcept(ctx, memory, record, context, count)
}

/// A C++ exception that finds no catch in a `noexcept` function: the
/// program ends. (A structured one goes on: eh2551.cpp's `noexcept4`.)
fn left_noexcept(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, context: u64, count: usize) -> ApiOutcome {
    if thrown(memory, record).is_none() {
        return ApiOutcome::wide(CONTINUE_SEARCH, count);
    }
    if trace() {
        eprintln!("[eh64] a C++ exception leaves a noexcept function: terminate()");
    }
    terminate(ctx, memory, record, context, count)
}

/// The end of the program for a C++ exception that has left a destructor
/// an unwind runs, or the copy constructor of a catch's variable: the
/// frames further out than that are the ones being unwound. (eh2551.cpp's
/// `dtor2` and `copythrows`: the UCRT ends the program for the second
/// without `set_terminate`'s handler.)
fn escaped(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, frame: u64, context: u64, count: usize) -> Option<ApiOutcome> {
    let thread = memory.current_thread();
    let (destructor, copy) = {
        let shared = ctx.shared.borrow();
        let left = |running: &[(u32, u64)]| running.iter().any(|&(t, sp)| t == thread && frame >= sp);
        (left(&shared.seh.cxx.destructors), left(&shared.seh.cxx.copies))
    };
    if !destructor && !copy || thrown(memory, record).is_none() {
        return None;
    }
    if trace() {
        let what = if copy { "the copy constructor of a catch's variable" } else { "a destructor run by an unwind" };
        eprintln!("[eh64] a C++ exception leaves {what}: terminate()");
    }
    if crate::win32::dlls::registry::crt().in_msvcrt_call(ctx, memory) {
        // (MSVCRT's `__uncaught_exception` says no in the handler.)
        ctx.shared.borrow_mut().seh.cxx.unwinding.retain(|&(t, _)| t != thread);
    } else if copy {
        eprintln!("[ucrt] an exception out of the copy constructor of a catch's variable: the program ends");
        return Some(ApiOutcome { exit_code: Some(eh::STATUS_STACK_BUFFER_OVERRUN), ..ApiOutcome::wide(CONTINUE_SEARCH, count) });
    }
    Some(terminate(ctx, memory, record, context, count))
}

/// `terminate` for the C++ exception `record`. The handler
/// `set_terminate` set may ask for it: for `throw;` it is the one being
/// handled.
fn terminate(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, context: u64, count: usize) -> ApiOutcome {
    let on = ApiOutcome::wide(CONTINUE_SEARCH, count);
    let thread = memory.current_thread();
    let rethrown = thrown(memory, record).is_some_and(|t| t.info == 0);
    let handled = ctx.shared.borrow().seh.cxx.catches.iter().rev().find(|a| a.thread == thread).map(|a| a.record);
    let current = handled.filter(|_| rethrown).unwrap_or(record);
    let crt = crate::win32::dlls::registry::crt();
    let (before, before_context) = crt.exchange_current_exception(ctx, memory, current, context);
    let ended = crt.terminate_call(ctx, memory);
    crt.exchange_current_exception(ctx, memory, before, before_context);
    ended.map_or(on, |outcome| ApiOutcome { exit_code: outcome.exit_code, ..on })
}

/// Which of the program's functions run by the handler no exception may
/// leave.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Guarded {
    Destructor,
    Copy,
}

impl Guarded {
    fn list(self, cxx: &mut Cxx) -> &mut Vec<(u32, u64)> {
        match self {
            Guarded::Destructor => &mut cxx.destructors,
            Guarded::Copy => &mut cxx.copies,
        }
    }
}

/// Call one, known while it runs ([`escaped`]).
fn guarded(ctx: &ApiContext, memory: &mut dyn GuestMemory, what: Guarded, function: u64, args: &[u64]) {
    let own = (memory.current_thread(), registers::stack_pointer(memory).unwrap_or(0));
    what.list(&mut ctx.shared.borrow_mut().seh.cxx).push(own);
    memory.call_guest_at(function, args);
    // (Other threads' may have come and gone since.)
    let mut shared = ctx.shared.borrow_mut();
    let running = what.list(&mut shared.seh.cxx);
    if let Some(index) = running.iter().rposition(|&d| d == own) {
        running.remove(index);
    }
}

/// Run the destructors of states from `from` on to `to`, not past `floor`.
#[allow(clippy::too_many_arguments)]
fn unwind_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, f: &FuncInfo, base: u64, establisher: u64, from: i32, to: i32, floor: i32) {
    let mut state = from;
    for _ in 0..=f.max_state.max(0) {
        if state == to || state <= floor || state < 0 || state >= f.max_state {
            break;
        }
        let entry = f.unwind_map + state as u64 * 8;
        let next = rd32(memory, entry) as i32;
        let action = rd32(memory, entry + 4);
        if trace() {
            eprintln!("[eh64] C++ unwind state {state} -> {next}{}", if action != 0 { format!(" via {:#x}", base + u64::from(action)) } else { String::new() });
        }
        if action != 0 {
            guarded(ctx, memory, Guarded::Destructor, base + u64::from(action), &[0, establisher]);
            if memory.resume_pending() || memory.stopping() {
                return;
            }
        }
        state = next;
    }
}

fn unwinding(ctx: &ApiContext, memory: &mut dyn GuestMemory, f: &FuncInfo, base: u64, view: &View, record: u64, flags: u32) {
    let p = |memory: &mut dyn GuestMemory, i: u64| rd64(memory, record + 0x20 + i * 8);
    let callback = ctx.shared.borrow().seh.cxx.callback.map(u64::from);
    let ours = rd32(memory, record) == STATUS_UNWIND_CONSOLIDATE
        && rd32(memory, record + 0x18) >= param::COUNT
        && callback.is_some_and(|c| c == p(memory, param::CALLBACK));
    let target = flags & EH_TARGET_UNWIND != 0;
    // A catch funclet's own states are its catch's; the parent's are left alone.
    let floor = view.funclet.map_or(-1, |index| f.tries[index].high);
    let to = if target && ours { p(memory, param::TARGET_STATE) as i32 } else { floor };
    // An exception leaves a catch block: its object dies, unless that is
    // the object again (a rethrow), which the catch further out takes.
    let leaving = if ours { p(memory, param::OBJECT) } else { 0 };
    let block = |index: usize| move |a: &Active| a.establisher == view.establisher && a.func == f.at && a.try_index == index;
    // (One whose funclet has no handler to say so.)
    if let Some(index) = view.active {
        left_catch(ctx, memory, leaving, block(index));
    }
    if !view.funclet.is_some_and(|region| emptied(ctx, memory.current_thread(), block(region))) {
        unwind_to(ctx, memory, f, base, view.establisher, view.state, to, floor);
    }
    if memory.resume_pending() || memory.stopping() || target {
        return;
    }
    let Some(region) = view.funclet else { return };
    left_catch(ctx, memory, leaving, block(region));
}

/// Whether a catch block of the thread's still has `object`.
fn held(ctx: &ApiContext, thread: u32, object: u64) -> bool {
    let shared = ctx.shared.borrow();
    object != 0 && shared.seh.cxx.catches.iter().any(|a| a.thread == thread && !a.destroyed && !a.left && a.thrown.object == object)
}

/// `throw;` in the code of the catch block whose frame this is (`which`)
/// and that nothing in the block catches: it is raised anew out of the
/// block, whose own objects are destroyed (`unwind`) before anybody
/// further out is asked, so before a catch's variable is filled there
/// (eh2551.cpp's `rethrow`: `~D(31)`, then `C(1) copied as 101`). Not
/// for a `throw;` in a function the block calls: that one's objects go
/// first, in the unwind to the catch.
fn leave_block(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    record: u64,
    context: u64,
    dc: u64,
    which: impl Fn(&Active) -> bool,
    unwind: impl FnOnce(&mut dyn GuestMemory),
) {
    if !thrown(memory, record).is_some_and(|t| t.info == 0) {
        return;
    }
    // (The context's Rsp is at the call's return address.)
    let (base, entry, sp) = (rd64(memory, dc + 8), rd64(memory, dc + 0x10), rd64(memory, context + 0x98));
    let call = rd64(memory, sp).wrapping_sub(base).wrapping_sub(1);
    if !(u64::from(rd32(memory, entry))..u64::from(rd32(memory, entry + 4))).contains(&call) {
        return;
    }
    let thread = memory.current_thread();
    let id = {
        let mut shared = ctx.shared.borrow_mut();
        let cxx = &mut shared.seh.cxx;
        let Some(block) = cxx.catches.iter_mut().rev().find(|a| a.thread == thread).filter(|a| which(a) && !a.emptied) else { return };
        block.emptied = true;
        cxx.next_id += 1;
        cxx.unwinding.push((thread, cxx.next_id));
        cxx.next_id
    };
    crate::win32::dlls::registry::crt().cxx_processing_throw(ctx, memory, 1);
    unwind(memory);
    if !memory.resume_pending() && !memory.stopping() {
        caught(ctx, memory, thread, id);
    }
}

/// Whether [`leave_block`] was done for the block that is `which`.
fn emptied(ctx: &ApiContext, thread: u32, which: impl Fn(&Active) -> bool) -> bool {
    ctx.shared.borrow().seh.cxx.catches.iter().rev().find(|a| a.thread == thread && which(a)).is_some_and(|a| a.emptied)
}

/// An exception leaves the thread's innermost catch block that is
/// `which`: its object dies, unless that is `leaving` (a rethrow).
fn left_catch(ctx: &ApiContext, memory: &mut dyn GuestMemory, leaving: u64, which: impl Fn(&Active) -> bool) {
    let thread = memory.current_thread();
    let dying = {
        let mut shared = ctx.shared.borrow_mut();
        let found = shared.seh.cxx.catches.iter_mut().rev().find(|a| a.thread == thread && which(a));
        match found {
            Some(active) if !active.destroyed && (active.thrown.object == 0 || active.thrown.object != leaving) => {
                active.destroyed = true;
                Some(active.thrown)
            }
            Some(active) => {
                active.left = true;
                None
            }
            None => None,
        }
    };
    let Some(thrown) = dying.filter(|thrown| !held(ctx, thread, thrown.object)) else { return };
    // Not counted meanwhile as uncaught (eh2551.cpp's `rethrow`:
    // `~C(9) uncaught=0`). MSVCRT's `__uncaught_exception` says 0 there
    // too; OTW's says 1, as its test of #2551 has it.
    let counted = if crate::win32::dlls::registry::crt().in_msvcrt_call(ctx, memory) {
        None
    } else {
        let mut shared = ctx.shared.borrow_mut();
        let unwinding = &mut shared.seh.cxx.unwinding;
        unwinding.iter().rposition(|&(t, _)| t == thread).map(|index| unwinding.remove(index))
    };
    if counted.is_some() {
        crate::win32::dlls::registry::crt().cxx_processing_throw(ctx, memory, -1);
    }
    destroy(memory, &thrown);
    if let Some(counted) = counted {
        ctx.shared.borrow_mut().seh.cxx.unwinding.push(counted);
        crate::win32::dlls::registry::crt().cxx_processing_throw(ctx, memory, 1);
    }
}

/// The unwind `id` of the thread's to a catch is over: its exception is
/// caught (or, `catch_it`'s, given up).
fn caught(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, id: u64) {
    let known = {
        let mut shared = ctx.shared.borrow_mut();
        let unwinding = &mut shared.seh.cxx.unwinding;
        let before = unwinding.len();
        unwinding.retain(|&(t, i)| !(t == thread && i == id));
        unwinding.len() < before
    };
    if known {
        crate::win32::dlls::registry::crt().cxx_processing_throw(ctx, memory, -1);
    }
}

/// Look for a catch of this frame's and go there; whether there is one.
#[allow(clippy::too_many_arguments)]
fn search(ctx: &ApiContext, memory: &mut dyn GuestMemory, f: &FuncInfo, base: u64, view: &View, record: u64, frame: u64, context: u64, dc: u64) -> bool {
    let thread = memory.current_thread();
    let mut code = rd32(memory, record);
    let mut original = record;
    let thrown = match thrown(memory, record) {
        // `throw;`: the exception being handled.
        Some(t) if t.info == 0 => {
            let current = ctx.shared.borrow().seh.cxx.catches.iter().rev().find(|a| a.thread == thread).copied();
            let Some(current) = current else {
                if trace() {
                    eprintln!("[eh64] a rethrow with no C++ exception being handled");
                }
                return false;
            };
            original = current.record;
            if current.thrown.info == 0 {
                code = rd32(memory, current.record);
                None
            } else {
                Some(current.thrown)
            }
        }
        other => other,
    };
    if thrown.is_none() && (f.ehs || code == STATUS_BREAKPOINT) {
        return false;
    }
    let types = match &thrown {
        Some(thrown) => catchables(memory, thrown),
        None => Vec::new(),
    };
    for (index, t) in f.tries.iter().enumerate() {
        if !(t.low <= view.state && view.state <= t.high) || Some(index) == view.active {
            continue;
        }
        // A catch funclet's frame: only the try blocks inside its catch.
        if let Some(region) = view.funclet {
            let r = &f.tries[region];
            if !(t.low > r.high && t.high <= r.catch_high) {
                continue;
            }
        }
        let found = match &thrown {
            Some(thrown) => t.catches.iter().find_map(|h| matching(memory, h, thrown, &types).map(|conv| (*h, conv))),
            // A structured exception: a `catch (...)` (the last) not compiled /EHs.
            None => t.catches.last().filter(|h| ellipsis(memory, h) && h.adjectives & HT_STD_DOTDOT == 0).map(|h| (*h, None)),
        };
        if let Some((h, conv)) = found {
            let catching = Catching { index, h, conv, thrown: thrown.unwrap_or_default(), record: original };
            catch_it(ctx, memory, f, base, view, &catching, frame, context, dc);
            return true;
        }
    }
    false
}

fn ellipsis(memory: &mut dyn GuestMemory, h: &Handler) -> bool {
    h.type_desc == 0 || rd8(memory, h.type_desc + 16) == 0
}

/// Whether catch `h` takes the object: `Some(None)` for `...`, else the
/// CatchableType it is caught as.
fn matching(memory: &mut dyn GuestMemory, h: &Handler, thrown: &Thrown, types: &[(u64, u64)]) -> Option<Option<u64>> {
    if ellipsis(memory, h) {
        return Some(None);
    }
    let attributes = rd32(memory, thrown.info);
    let wanted = type_name(memory, h.type_desc);
    for &(catchable, descriptor) in types {
        if descriptor != h.type_desc && type_name(memory, descriptor) != wanted {
            continue;
        }
        let properties = rd32(memory, catchable);
        if properties & CT_BY_REFERENCE_ONLY != 0 && h.adjectives & HT_REFERENCE == 0 {
            continue;
        }
        // A const, volatile or unaligned object needs a catch that is too.
        if [HT_CONST, HT_VOLATILE, HT_UNALIGNED].iter().any(|&bit| attributes & bit != 0 && h.adjectives & bit == 0) {
            continue;
        }
        return Some(Some(catchable));
    }
    None
}

/// The object's address as the CatchableType's class (a base's subobject).
fn adjust(memory: &mut dyn GuestMemory, object: u64, catchable: u64) -> u64 {
    let mdisp = rd32(memory, catchable + 8) as i32;
    let pdisp = rd32(memory, catchable + 12) as i32;
    let vdisp = rd32(memory, catchable + 16) as i32;
    let mut at = object.wrapping_add(mdisp as i64 as u64);
    if pdisp >= 0 {
        let vbtable = rd64(memory, object.wrapping_add(pdisp as u64));
        let offset = rd32(memory, vbtable.wrapping_add(vdisp as i64 as u64)) as i32;
        at = at.wrapping_add(pdisp as u64).wrapping_add(offset as i64 as u64);
    }
    at
}

/// Fill the catch's variable: a reference, a copy of a simple type (a
/// pointer adjusted to the class caught), or a class copied (with its
/// copy constructor when it has one).
fn build_catch_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, establisher: u64, h: &Handler, catchable: u64, thrown: &Thrown) {
    if h.catch_obj == 0 || ellipsis(memory, h) {
        return;
    }
    let dest = establisher.wrapping_add(h.catch_obj as i64 as u64);
    let properties = rd32(memory, catchable);
    if h.adjectives & HT_REFERENCE != 0 {
        let at = adjust(memory, thrown.object, catchable);
        let _ = memory.write_u64_at(dest, at);
        return;
    }
    let size = rd32(memory, catchable + 20).min(0x1_0000) as usize;
    if properties & CT_SIMPLE != 0 {
        let bytes = rd_bytes(memory, thrown.object, size).unwrap_or_default();
        let _ = memory.write_bytes_at(dest, &bytes);
        if size == 8 {
            let pointer = rd64(memory, dest);
            if pointer != 0 {
                let at = adjust(memory, pointer, catchable);
                let _ = memory.write_u64_at(dest, at);
            }
        }
        return;
    }
    let source = adjust(memory, thrown.object, catchable);
    let copy = rd32(memory, catchable + 24);
    if copy == 0 {
        let bytes = rd_bytes(memory, source, size).unwrap_or_default();
        let _ = memory.write_bytes_at(dest, &bytes);
    } else if properties & CT_VIRTUAL_BASE != 0 {
        guarded(ctx, memory, Guarded::Copy, thrown.base + u64::from(copy), &[dest, source, 1]);
    } else {
        guarded(ctx, memory, Guarded::Copy, thrown.base + u64::from(copy), &[dest, source]);
    }
}

fn catch_block_thunk(ctx: &ApiContext) -> Option<u32> {
    let cached = ctx.shared.borrow().seh.cxx.callback;
    if cached.is_some() {
        return cached;
    }
    let thunk = crate::win32::kernel32::import_thunk(ctx, "KERNEL32.dll", CATCH_BLOCK)?;
    ctx.shared.borrow_mut().seh.cxx.callback = Some(thunk);
    Some(thunk)
}

/// The catch found.
struct Catching {
    index: usize,
    h: Handler,
    conv: Option<u64>,
    thrown: Thrown,
    /// The record of the exception (the original one for a rethrow).
    record: u64,
}

/// Take the exception: the catch's variable, then the unwind to this
/// frame, whose consolidation runs the catch block.
#[allow(clippy::too_many_arguments)]
fn catch_it(ctx: &ApiContext, memory: &mut dyn GuestMemory, f: &FuncInfo, base: u64, view: &View, c: &Catching, frame: u64, context: u64, dc: u64) {
    let Some(callback) = catch_block_thunk(ctx) else {
        eprintln!("[eh64] C++ catch: no thunk for the catch block; searching on");
        return;
    };
    if let Some(conv) = c.conv {
        build_catch_object(ctx, memory, view.establisher, &c.h, conv, &c.thrown);
        if memory.resume_pending() || memory.stopping() {
            return;
        }
    }
    let thread = memory.current_thread();
    let id = {
        let mut shared = ctx.shared.borrow_mut();
        let cxx = &mut shared.seh.cxx;
        cxx.next_id += 1;
        cxx.unwinding.push((thread, cxx.next_id));
        cxx.next_id
    };
    // (`*__processing_throw()`, which the UCRT counts them in.)
    crate::win32::dlls::registry::crt().cxx_processing_throw(ctx, memory, 1);
    let mut params = [0u64; param::COUNT_COMPRESSED as usize];
    params[param::CALLBACK as usize] = u64::from(callback);
    params[param::ESTABLISHER as usize] = view.establisher;
    params[param::HANDLER as usize] = base + u64::from(c.h.handler);
    params[param::TARGET_STATE as usize] = f.tries[c.index].low as i64 as u64;
    params[param::CONTEXT as usize] = context;
    params[5] = dc;
    params[param::RECORD as usize] = c.record;
    params[param::OBJECT as usize] = c.thrown.object;
    params[param::INFO as usize] = c.thrown.info;
    params[param::BASE as usize] = c.thrown.base;
    params[param::FUNC as usize] = f.at;
    params[param::TRY as usize] = c.index as u64;
    params[param::ID as usize] = id;
    params[param::CONTINUATIONS as usize..].copy_from_slice(&c.h.continuations);
    let count = if f.compressed { param::COUNT_COMPRESSED } else { param::COUNT };
    let block = alloc(ctx, context64::RECORD_SIZE);
    let _ = memory.write_bytes_at(block, &context64::record(STATUS_UNWIND_CONSOLIDATE, EH_NONCONTINUABLE, 0, &params[..count as usize]));
    if trace() {
        eprintln!("[eh64] C++ catch at {:#x} (try {}, frame {:#x}, object {:#x})", params[2], c.index, view.establisher, c.thrown.object);
    }
    let control_pc = rd64(memory, dc);
    unwind(ctx, memory, frame, control_pc, block, 0);
    caught(ctx, memory, thread, id);
    release(ctx, block);
}

/// `OTW_CxxCallCatchBlock64(record)`: the consolidation callback. The
/// catch funclet runs (given the function's frame); its object dies when
/// it is done. Where to go on, or 0 when it never returned.
pub(super) fn call_catch_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64) -> u64 {
    let p = |memory: &mut dyn GuestMemory, i: u64| rd64(memory, record + 0x20 + i * 8);
    let thread = memory.current_thread();
    let id = p(memory, param::ID);
    let handler = p(memory, param::HANDLER);
    let compressed = rd32(memory, record + 0x18) >= param::COUNT_COMPRESSED;
    let active = Active {
        thread,
        id,
        handler,
        establisher: p(memory, param::ESTABLISHER),
        func: p(memory, param::FUNC),
        try_index: p(memory, param::TRY) as usize,
        thrown: Thrown { object: p(memory, param::OBJECT), info: p(memory, param::INFO), base: p(memory, param::BASE) },
        record: p(memory, param::RECORD),
        destroyed: false,
        left: false,
        emptied: false,
    };
    // The catch block begins: the exception is caught.
    caught(ctx, memory, thread, id);
    ctx.shared.borrow_mut().seh.cxx.catches.push(active);
    if trace() {
        eprintln!("[eh64] C++ catch block {handler:#x}, frame {:#x}", active.establisher);
    }
    // What `std::current_exception` reads in the catch block.
    let context = p(memory, param::CONTEXT);
    let crt = crate::win32::dlls::registry::crt();
    let before = crt.exchange_current_exception(ctx, memory, active.record, context);
    let mut continuation = memory.call_guest_at(handler, &[0, active.establisher]);
    crt.exchange_current_exception(ctx, memory, before.0, before.1);
    if compressed {
        let continuations = [p(memory, param::CONTINUATIONS), p(memory, param::CONTINUATIONS + 1)];
        continuation = continuation.map(|answer| continuations.get(answer as usize).copied().filter(|&at| at != 0).unwrap_or(answer));
    }
    let done = {
        let mut shared = ctx.shared.borrow_mut();
        let catches = &mut shared.seh.cxx.catches;
        catches.iter().rposition(|a| a.thread == thread && a.id == id).map(|index| catches.remove(index))
    };
    if memory.resume_pending() || memory.stopping() {
        return 0;
    }
    // (Unless it was rethrown and caught inside a block that has it.)
    if !done.is_some_and(|a| a.destroyed) && !held(ctx, thread, active.thrown.object) {
        destroy(memory, &active.thrown);
    }
    continuation.unwrap_or(0)
}
