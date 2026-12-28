//! Synchronization barriers: InitializeSynchronizationBarrier,
//! EnterSynchronizationBarrier, DeleteSynchronizationBarrier, and NTDLL's
//! RtlInitBarrier, RtlBarrier and RtlDeleteBarrier under them (#2260).
//!
//! As Windows did in `kern2260.c` (section `bar`): the threads of a round
//! wait until as many as the barrier is for have entered; one of them
//! gets TRUE, the others FALSE, and the next round begins. A count of 0
//! or less and a spin count below -1 are ERROR_INVALID_PARAMETER (NTDLL's
//! own takes any). The flags of Enter say how to wait (spin, block, no
//! safe delete): here every thread sleeps, whatever they say. Nothing
//! sets the last error on success.
//!
//! The barrier is the program's memory (32 bytes, 24 in a 32-bit
//! process), opaque to it. OTW keeps in it how many threads it is for,
//! how many have entered, and the round's number: what the threads wait
//! on. A number is never used twice in a process, so that a thread that
//! wakes up late finds another one even when the barrier was made anew
//! meanwhile.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{set_error, whole};
use crate::win32::{sync, ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_PARAMETER: u32 = 87;

const COUNT: u64 = 0;
const ENTERED: u64 = 4;
const ROUND: u64 = 8;

/// The rounds' numbers of a process: the last one used.
#[derive(Debug, Default)]
struct Rounds(u32);

fn next_round(ctx: &ApiContext) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let rounds = shared.ext.get_mut::<Rounds>();
    rounds.0 = rounds.0.wrapping_add(1);
    rounds.0
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "InitializeSynchronizationBarrier" | "RtlInitBarrier" => 3,
        "EnterSynchronizationBarrier" | "RtlBarrier" => 2,
        "DeleteSynchronizationBarrier" | "RtlDeleteBarrier" => 1,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let barrier = whole(ctx, args, 0);
    Some(match name {
        "InitializeSynchronizationBarrier" if args[1] as i32 <= 0 || (args[2] as i32) < -1 => {
            set_error(ctx, ERROR_INVALID_PARAMETER);
            0
        }
        "InitializeSynchronizationBarrier" => {
            init(ctx, memory, barrier, args[1]);
            1
        }
        "RtlInitBarrier" => {
            init(ctx, memory, barrier, args[1]);
            0
        }
        "EnterSynchronizationBarrier" | "RtlBarrier" => u32::from(enter(ctx, memory, barrier)),
        "DeleteSynchronizationBarrier" => 1,
        _ => 0,
    })
}

fn init(ctx: &ApiContext, memory: &mut dyn GuestMemory, barrier: u64, count: u32) {
    let round = next_round(ctx);
    for (field, value) in [(COUNT, count), (ENTERED, 0), (ROUND, round)] {
        let _ = memory.write_u32_at(barrier + field, value);
    }
}

/// Whether the thread is the one of its round that gets TRUE: the last to
/// enter. (False also for one that came off the CPU: it makes the call
/// again, and goes on waiting for the same round.)
fn enter(ctx: &ApiContext, memory: &mut dyn GuestMemory, barrier: u64) -> bool {
    const CALL: &str = "EnterSynchronizationBarrier";
    let thread = memory.current_thread();
    let key = [barrier as u32, (barrier >> 32) as u32];
    let round = match sync::made_again(ctx, thread, CALL, &key) {
        Some(round) => round,
        None => {
            let read = |memory: &mut dyn GuestMemory, field| memory.read_u32_at(barrier + field).unwrap_or(0);
            let (count, entered, round) = (read(memory, COUNT), read(memory, ENTERED) + 1, read(memory, ROUND));
            if entered >= count {
                let next = next_round(ctx);
                let _ = memory.write_u32_at(barrier + ENTERED, 0);
                let _ = memory.write_u32_at(barrier + ROUND, next);
                sync::wake(ctx, barrier + ROUND, true);
                return true;
            }
            let _ = memory.write_u32_at(barrier + ENTERED, entered);
            round
        }
    };
    while memory.read_u32_at(barrier + ROUND) == Some(round) {
        sync::wait_on_address(ctx, memory, barrier + ROUND, round.to_le_bytes().to_vec(), u32::MAX);
        if ctx.shared.borrow().sync.waits_for_thread(thread) {
            sync::came_off_in(ctx, thread, CALL, &key, round);
            break;
        }
    }
    false
}

#[cfg(test)]
#[path = "kernel32_barrier_tests.rs"]
mod tests;
