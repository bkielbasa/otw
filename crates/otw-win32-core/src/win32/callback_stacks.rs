//! The stacks a program's callbacks run on in threads OTW made (#2595).
//!
//! Windows calls a program back on threads whose stacks are what the
//! program's header reserves (`scripts/windows-oracle/notes/stack2587.md`,
//! `pool2595.md`): 1 MiB from most linkers, more when a program asks for
//! more. Its thread pool runs hundreds of timers and waits on a few such
//! threads.
//!
//! OTW has a thread for each timer and each registered wait, which waits
//! nearly all its life; with the header's reserve each, a few hundred of
//! them would take all of a 32-bit program's addresses. So such a thread
//! waits on a small stack of its own ([`WAITING_STACK`]) and is lent one of
//! the header's size for as long as a callback runs, as a fiber has a stack
//! of its own: the thread, its id, its TEB and its thread-local storage stay
//! the same, the TEB's stack bounds are the lent stack's. There are then as
//! many large stacks as callbacks under way.
//!
//! - [`enter`] goes on in a callback on a lent stack (`own_code::enter`).
//! - The callback returns into the thread's entry, still on the lent stack.
//!   [`leave`] then sends the thread through its entry once more, on its own
//!   stack; there the lent one is given back. It is never given to another
//!   thread, nor unmapped, with this one still on it.
//! - A thread that ends inside a callback (ExitThread) gives its stack back
//!   once it has ended ([`ended`]).
//!
//! A thread there is only one of (a wave device's, the network's, ...) has
//! a stack of the header's size from the start ([`thread`]).
//!
//! A stack costs addresses, its pages come when touched, and no commit is
//! charged for it, as for any thread's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::kernel::layout::{TEB64_DEALLOCATION_STACK, TIB32_DEALLOCATION_STACK};
use crate::kernel::stack::MOST_64;
use crate::win32::own_code::{self, Start};
use crate::win32::{vmem, ApiContext, GuestMemory};

/// The stack of a thread that waits for something to call the program for.
pub const WAITING_STACK: u32 = 0x1_0000;
/// What a callback gets where there is no room for the header's reserve:
/// the size linkers ask for.
const SMALLER: u32 = 0x10_0000;
/// How many stacks are kept for the next callbacks, and the most addresses
/// they may take together.
const KEPT: usize = 4;
const KEPT_BYTES: u64 = 0x200_0000;
/// How far below a lent stack's top the thread goes on: there is something
/// above the first frame, as on a new thread's stack.
const HEADROOM: u32 = 0x100;

/// A stack: its bottom and its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stack {
    low: u32,
    size: u32,
}

/// A thread's stack fields in its TEB: StackBase, StackLimit,
/// DeallocationStack.
type Bounds = [u64; 3];

/// A lent stack.
#[derive(Clone, Copy, Debug)]
struct Lent {
    stack: Stack,
    /// The bounds of the thread's own stack.
    own: Bounds,
    /// The callback has returned and the thread is back on its own stack.
    left: bool,
}

/// The callback stacks of a process: those lent, by thread, and those kept
/// for the next callback.
#[derive(Debug, Default)]
pub struct Stacks {
    lent: HashMap<u32, Lent>,
    kept: Vec<Stack>,
}

impl Stacks {
    /// `thread` ended; the stack it was lent, if it ended in a callback, is
    /// free.
    pub fn ended(&mut self, thread: u32) {
        if let Some(lent) = self.lent.remove(&thread) {
            self.kept.push(lent.stack);
        }
    }

    /// The kept stacks that are too many, or not of `size`: to be unmapped.
    fn surplus(&mut self, size: u32) -> Vec<Stack> {
        let most = KEPT.min((KEPT_BYTES / u64::from(size.max(1))) as usize);
        let (mut keep, mut drop): (Vec<Stack>, Vec<Stack>) = self.kept.drain(..).partition(|stack| stack.size == size);
        drop.extend(keep.drain(most.min(keep.len())..));
        self.kept = keep;
        drop
    }
}

/// The stack Windows gives this program's callbacks.
fn wanted(ctx: &ApiContext) -> u32 {
    let header = ctx.shared.borrow().stack;
    header.reserve_for(0, 0).min(MOST_64) as u32
}

fn unmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, stacks: Vec<Stack>) {
    const MEM_RELEASE: u32 = 0x8000;
    for stack in stacks {
        let _ = vmem::free(ctx, memory, stack.low, 0, MEM_RELEASE);
    }
}

/// A stack for a callback of the program's: one kept, or a new one, made
/// smaller where there is no room. None: the thread's own is as good, or
/// all there is.
fn take(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<Stack> {
    let size = wanted(ctx);
    if size <= WAITING_STACK {
        return None;
    }
    let (kept, surplus) = {
        let mut shared = ctx.shared.borrow_mut();
        let stacks = &mut shared.callback_stacks;
        let kept = stacks.kept.iter().position(|stack| stack.size == size).map(|at| stacks.kept.swap_remove(at));
        (kept, stacks.surplus(size))
    };
    unmap(ctx, memory, surplus);
    if kept.is_some() {
        return kept;
    }
    [size, SMALLER].into_iter().filter(|&s| s <= size).find_map(|size| vmem::alloc_stack(ctx, memory, size).map(|low| Stack { low, size }))
}

/// Where the running thread's TEB has its stack's bounds.
fn fields(memory: &dyn GuestMemory) -> [u32; 3] {
    let teb = memory.current_tib();
    if memory.ptr_size() == 8 { [teb + 8, teb + 0x10, teb + TEB64_DEALLOCATION_STACK] } else { [teb + 4, teb + 8, teb + TIB32_DEALLOCATION_STACK as u32] }
}

fn bounds(memory: &mut dyn GuestMemory) -> Bounds {
    fields(memory).map(|at| memory.read_ptr(at).unwrap_or(0))
}

fn set_bounds(memory: &mut dyn GuestMemory, bounds: Bounds) {
    for (at, value) in fields(memory).into_iter().zip(bounds) {
        let _ = memory.write_ptr(at, value);
    }
}

/// Lend the running thread, which waits on its own stack from `start`, a
/// stack for the program's code: where it goes on ([`own_code::enter`]).
/// `start` itself where there is none to lend.
pub fn lend(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: Start) -> Start {
    let Some(stack) = take(ctx, memory) else { return start };
    let own = bounds(memory);
    let top = stack.low + stack.size;
    set_bounds(memory, [top.into(), stack.low.into(), stack.low.into()]);
    let thread = memory.current_thread();
    ctx.shared.borrow_mut().callback_stacks.lent.insert(thread, Lent { stack, own, left: false });
    // (At an x64 function's entry RSP is 8 mod 16.)
    let slot = if memory.ptr_size() == 8 && !memory.is_arm64() { 8 } else { 0 };
    Start { sp: u64::from(top - HEADROOM - slot), end: start.end }
}

/// [`own_code::enter`] on a stack of the size Windows gives a callback. The
/// entry `back` calls [`leave`] first of all when the callback returns.
pub fn enter(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: Start, function: u64, args: &[u64], back: u64) -> bool {
    let lent = lend(ctx, memory, start);
    if own_code::enter(memory, lent, function, args, back) {
        return true;
    }
    // (The runner cannot say where the thread is: it stays where it is.)
    let thread = memory.current_thread();
    let lent = ctx.shared.borrow_mut().callback_stacks.lent.remove(&thread);
    if let Some(lent) = lent {
        set_bounds(memory, lent.own);
        keep(ctx, memory, lent.stack);
    }
    false
}

/// The running thread, in its entry `entry(param)`, waits again. True: its
/// callback has just returned and it was on the lent stack still; it goes
/// on in the entry once more, on its own stack from `start`, and the entry
/// returns now. False: it is on its own stack.
pub fn leave(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: Start, entry: u64, param: u32) -> bool {
    let thread = memory.current_thread();
    let Some(lent) = ctx.shared.borrow().callback_stacks.lent.get(&thread).copied() else { return false };
    if !lent.left {
        set_bounds(memory, lent.own);
        if own_code::enter(memory, start, entry, &[param.into()], start.end) {
            if let Some(lent) = ctx.shared.borrow_mut().callback_stacks.lent.get_mut(&thread) {
                lent.left = true;
            }
            return true;
        }
    }
    ctx.shared.borrow_mut().callback_stacks.lent.remove(&thread);
    keep(ctx, memory, lent.stack);
    false
}

/// A stack no thread is on any more: kept for the next callback, or
/// unmapped when there are enough.
fn keep(ctx: &ApiContext, memory: &mut dyn GuestMemory, stack: Stack) {
    let size = wanted(ctx);
    let surplus = {
        let mut shared = ctx.shared.borrow_mut();
        shared.callback_stacks.kept.push(stack);
        shared.callback_stacks.surplus(size)
    };
    unmap(ctx, memory, surplus);
}

/// A thread at the built-in `entry(param)` that calls the program back and
/// that the program has few of: its stack is what Windows gives such a
/// thread from the start, or a smaller one where there is no room.
pub fn thread(ctx: &ApiContext, memory: &mut dyn GuestMemory, entry: u32, param: u32) -> Option<u32> {
    let size = wanted(ctx);
    [size, SMALLER, WAITING_STACK].into_iter().filter(|&s| s <= size).find_map(|size| crate::win32::dll_notices::own_thread(ctx, memory, entry, param, size))
}

#[cfg(test)]
#[path = "callback_stacks_tests.rs"]
mod tests;
