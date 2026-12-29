//! Whose whole arguments a handler sees (#2066).
//!
//! `whole_arg` takes a 64-bit program's argument `i` whole for the narrow
//! argument `i` when the call in progress has as many arguments and the
//! low halves are the same. A call OTW makes itself in the middle of the
//! program's (a W function's A call, a forwarder, an Ex function's plain
//! one, a COM method's API call) with the program's count matched the
//! program's arguments wherever a value of its own had the same low half:
//! its own 0 where the program gave a pointer at 0x8_0000_0000, a size
//! 0x100 where the program's pointer was 0x8_0000_0100.
//!
//! So every call has a scope of its own:
//!
//! - the program's call (`x64::dispatch`, `program_call`): its arguments;
//! - a call OTW makes through `dispatch_with_memory` or
//!   `dispatch_forwarded` (`own_call`): none, all narrow, unless it
//!   * was offered whole arguments of its own (`as_call`), or
//!   * passes on the very argument list of the call it is made in, or a
//!     part of it (the same memory: `args`, `&args[..4]`), whose whole
//!     arguments it keeps;
//! - a handler OTW calls directly inside `as_call`: the offered ones.
//!
//! An offer is taken by the first call made (`own_call`) or by the first
//! handler that reads whole arguments (`whole_arg`), whichever comes
//! first; calls nested in that one see none again. Every scope is undone
//! when its call returns, early, on an error or unwinding, and a guest
//! callback's own API calls (through `x64::dispatch`) start a scope of
//! their own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fits;
use crate::win32::{ApiContext, SharedState};

/// A scope's state as it was before.
struct Saved {
    /// The arguments, if the scope replaced them.
    args: Option<Vec<u64>>,
    offered: bool,
    list: (usize, usize),
}

impl Saved {
    fn restore(self, shared: &mut SharedState) {
        let data = &mut shared.wide_data;
        if let Some(args) = self.args {
            data.args = args;
        }
        data.offered.set(self.offered);
        data.list = self.list;
    }
}

/// Undoes a scope when dropped.
#[must_use]
pub(crate) struct Scope<'a> {
    ctx: &'a ApiContext,
    saved: Option<Saved>,
}

impl Drop for Scope<'_> {
    fn drop(&mut self) {
        if let Some(saved) = self.saved.take() {
            // (Unwinding with the state borrowed: nothing to restore to.)
            if let Ok(mut shared) = self.ctx.shared.try_borrow_mut() {
                saved.restore(&mut shared);
            }
        }
    }
}

fn list_of(narrow: &[u32]) -> (usize, usize) {
    (narrow.as_ptr() as usize, narrow.len())
}

/// The arguments a scope offers: none when every one fits (they are
/// then their low halves).
fn offered_args(values: &[u64]) -> Vec<u64> {
    if values.iter().all(|&value| fits(value)) { Vec::new() } else { values.to_vec() }
}

/// The scope of a call OTW makes itself with the narrow arguments
/// `narrow`: an offer made for it (`as_call`), the arguments of the call
/// it is made in if `narrow` is that call's very list, else none.
fn enter<'a>(ctx: &'a ApiContext, narrow: &[u32]) -> Scope<'a> {
    let mut shared = ctx.shared.borrow_mut();
    let data = &mut shared.wide_data;
    if data.offered.get() {
        data.offered.set(false);
        let saved = Saved { args: None, offered: true, list: std::mem::replace(&mut data.list, list_of(narrow)) };
        return Scope { ctx, saved: Some(saved) };
    }
    if data.args.is_empty() {
        return Scope { ctx, saved: None };
    }
    let part = within(data.list, data.args.len(), narrow);
    if part == Some((0, data.args.len())) {
        // The call's very list, passed on.
        return Scope { ctx, saved: None };
    }
    // A part of it passed on (`&args[..4]`): those arguments whole.
    let own = part.map_or_else(Vec::new, |(start, end)| offered_args(&data.args[start..end]));
    let saved = Saved { args: Some(std::mem::replace(&mut data.args, own)), offered: false, list: std::mem::replace(&mut data.list, list_of(narrow)) };
    Scope { ctx, saved: Some(saved) }
}

/// Where `narrow` lies in the list `list` (address, length) of the call
/// whose `count` whole arguments are laid out as it: the range of them it
/// is, if it is that list or a part of it (the same memory, the same
/// values passed on).
fn within(list: (usize, usize), count: usize, narrow: &[u32]) -> Option<(usize, usize)> {
    let (start, length) = list;
    let at = narrow.as_ptr() as usize;
    if narrow.is_empty() || length != count || at < start || (at - start) % core::mem::size_of::<u32>() != 0 {
        return None;
    }
    let first = (at - start) / core::mem::size_of::<u32>();
    (first + narrow.len() <= length).then_some((first, first + narrow.len()))
}

/// Run `f`, a call OTW makes itself with the narrow arguments `narrow`
/// (`dispatch_with_memory`, `dispatch_forwarded`), in its own scope.
pub(crate) fn own_call<R>(ctx: &ApiContext, narrow: &[u32], f: impl FnOnce() -> R) -> R {
    let _scope = enter(ctx, narrow);
    f()
}

/// The scope of a call of the program's own: none until `program_args`
/// gives its arguments, whatever call it was made in (a guest callback
/// in the middle of OTW's call).
pub(crate) fn program_call(ctx: &ApiContext) -> Scope<'_> {
    let mut shared = ctx.shared.borrow_mut();
    let data = &mut shared.wide_data;
    let saved = Saved {
        args: Some(std::mem::take(&mut data.args)),
        offered: data.offered.replace(false),
        list: std::mem::replace(&mut data.list, (0, 0)),
    };
    Scope { ctx, saved: Some(saved) }
}

/// The program's call's whole arguments (laid out as `narrow`, its
/// narrow list), inside its `program_call` scope.
pub(crate) fn program_args(ctx: &ApiContext, whole: Vec<u64>, narrow: &[u32]) {
    let mut shared = ctx.shared.borrow_mut();
    let data = &mut shared.wide_data;
    data.list = if whole.is_empty() { (0, 0) } else { list_of(narrow) };
    data.args = whole;
    data.offered.set(false);
}

/// Run `f` as a call of OTW's own whose arguments are `values`, whole (a
/// W function's A call, a forwarder's call, a method of one of OTW's
/// objects that OTW itself calls in the middle of a program's call): the
/// call `f` makes (`dispatch_with_memory`), or the handler it calls
/// directly, finds these in [`whole_arg`](super::whole_arg), never the
/// program's call's. Undone when `f` returns.
pub fn as_call<R>(ctx: &ApiContext, values: &[u64], f: impl FnOnce() -> R) -> R {
    let _scope = {
        let mut shared = ctx.shared.borrow_mut();
        let data = &mut shared.wide_data;
        let saved = Saved {
            args: Some(std::mem::replace(&mut data.args, offered_args(values))),
            offered: data.offered.replace(true),
            list: std::mem::replace(&mut data.list, (0, 0)),
        };
        Scope { ctx, saved: Some(saved) }
    };
    f()
}

/// [`as_call`] for a handler that holds the process's state borrowed.
pub fn as_call_in<R>(shared: &mut SharedState, values: &[u64], f: impl FnOnce(&mut SharedState) -> R) -> R {
    let data = &mut shared.wide_data;
    let saved = Saved {
        args: Some(std::mem::replace(&mut data.args, offered_args(values))),
        offered: data.offered.replace(true),
        list: std::mem::replace(&mut data.list, (0, 0)),
    };
    let result = f(shared);
    saved.restore(shared);
    result
}

/// The whole arguments of a call whose thread gave the process's lock up
/// in the middle of it (#2874).
#[derive(Debug)]
pub(crate) struct KeptCall {
    args: Vec<u64>,
    offered: bool,
    list: (usize, usize),
    result: Option<(u32, u64)>,
}

/// How many calls' arguments are kept at once: more threads than that do
/// not wait in the middle of a call with a pointer above 4 GiB; beyond,
/// the oldest (a thread that was ended while it waited) is forgotten.
const KEPT: usize = 1024;

/// Keep the whole arguments of the call in progress for its thread, which
/// gives the process's lock up (it waits, sleeps, does slow work without
/// the lock, or runs program code in the middle of the call): they are
/// the process's, and another thread's call sets them to its own
/// meanwhile. CreateProcess looked for its program without the lock and
/// then read its STARTUPINFO and environment, in Chromium's heap above
/// 4 GiB, at their low halves: whatever was there the child got as its
/// STARTUPINFO (#2874). Returns the ticket [`take_back`] takes; 0 for a
/// call with none (every 32-bit program's, and most of a 64-bit one's).
pub(crate) fn keep(shared: &SharedState) -> u32 {
    let data = &shared.wide_data;
    if data.args.is_empty() && !data.offered.get() && data.list == (0, 0) && data.result.is_none() {
        return 0;
    }
    let ticket = match data.ticket.get().wrapping_add(1) {
        0 => 1,
        ticket => ticket,
    };
    data.ticket.set(ticket);
    let mut kept = data.kept.borrow_mut();
    while kept.len() >= KEPT {
        kept.pop_first();
    }
    kept.insert(ticket, KeptCall { args: data.args.clone(), offered: data.offered.get(), list: data.list, result: data.result });
    ticket
}

/// The call's whole arguments back, as [`keep`] found them, now that its
/// thread has the lock again: whatever other threads' calls left there
/// goes (they take their own back the same way).
pub(crate) fn take_back(shared: &mut SharedState, ticket: u32) {
    let data = &mut shared.wide_data;
    let call = match ticket {
        0 => KeptCall { args: Vec::new(), offered: false, list: (0, 0), result: None },
        // (Taken back already: as it is.)
        ticket => match data.kept.borrow_mut().remove(&ticket) {
            Some(call) => call,
            None => return,
        },
    };
    data.args = call.args;
    data.offered.set(call.offered);
    data.list = call.list;
    data.result = call.result;
}

/// For tests: another thread of the process is in the middle of a call
/// of its own with the whole arguments `whole` (it took the lock while
/// this thread's call had given it up, and waits in its turn).
#[cfg(any(test, feature = "testing"))]
pub fn another_threads_call(ctx: &ApiContext, whole: &[u64]) {
    let mut shared = ctx.shared.borrow_mut();
    let data = &mut shared.wide_data;
    data.args = whole.to_vec();
    data.offered.set(false);
    // (A list of its own: nothing of this thread's is a part of it.)
    data.list = (1, whole.len());
}

/// [`as_call`] for a 64-bit function of OTW's that hands its arguments
/// (`values` among them) on to the subsystem.
pub fn with_whole<R>(ctx: &ApiContext, values: &[u64], f: impl FnOnce() -> R) -> R {
    as_call(ctx, values, f)
}
