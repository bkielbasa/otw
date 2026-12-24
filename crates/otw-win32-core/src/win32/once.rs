//! One-time initialisation: InitOnceBeginInitialize, InitOnceComplete and
//! InitOnceExecuteOnce, and ntdll's RtlRunOnce* under them.
//!
//! The INIT_ONCE (RTL_RUN_ONCE) is one pointer. Its low two bits say where
//! it is, as on Windows; the rest is the context once done, and here the
//! initialising thread while a synchronous initialisation is under way:
//!
//! | value              | state                                        |
//! |--------------------|----------------------------------------------|
//! | 0                  | not started                                  |
//! | thread << 2 \| 1   | under way on `thread` (synchronous)          |
//! | 3                  | under way (INIT_ONCE_ASYNC: any thread may)  |
//! | context \| 2       | done                                         |
//!
//! A thread that begins a synchronous initialisation another thread has
//! under way waits until it is done (or failed, and then it is its turn).
//! It did not wait when threads take turns on one CPU, and two threads
//! both ran an initialisation that was meant to run once (#124).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{kernel::memory::{GuestMemory, GuestMemoryAt}, win32::ApiContext};

pub const CHECK_ONLY: u32 = 1;
pub const ASYNC: u32 = 2;
pub const INIT_FAILED: u32 = 4;

const STATE: u64 = 3;
const UNDER_WAY: u64 = 1;
const DONE: u64 = 2;
const UNDER_WAY_ASYNC: u64 = 3;

/// What beginning an initialisation found.
#[derive(Debug, PartialEq, Eq)]
pub enum Begin {
    /// Done before: its context.
    Done(u64),
    /// The caller initialises (it calls Complete afterwards).
    Pending,
    /// INIT_ONCE_CHECK_ONLY and not done.
    NotDone,
    /// Flags that do not fit the initialisation's state.
    Invalid,
    /// The caller came off the CPU waiting for another thread's
    /// initialisation: the call is made again when it runs next.
    OffCpu,
}

/// Begin an initialisation (`flags`: CHECK_ONLY, ASYNC). `once` is whole:
/// a 64-bit program's INIT_ONCE may be above 4 GiB (#1963).
pub fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, once: u64, flags: u32) -> Begin {
    if flags & !(CHECK_ONLY | ASYNC) != 0 || flags == CHECK_ONLY | ASYNC {
        return Begin::Invalid;
    }
    let thread = memory.current_thread();
    loop {
        let value = memory.read_ptr_at(once).unwrap_or(0);
        match value & STATE {
            DONE => return Begin::Done(value & !STATE),
            _ if flags & CHECK_ONLY != 0 => return Begin::NotDone,
            0 => {
                let taken = if flags & ASYNC != 0 { UNDER_WAY_ASYNC } else { (u64::from(thread) << 2) | UNDER_WAY };
                let _ = memory.write_ptr_at(once, taken);
                return Begin::Pending;
            }
            UNDER_WAY_ASYNC if flags & ASYNC != 0 => return Begin::Pending,
            UNDER_WAY_ASYNC => return Begin::Invalid,
            _ if flags & ASYNC != 0 => return Begin::Invalid,
            _ => {
                // Under way on another thread: wait for it.
                let owner = (value >> 2) as u32;
                if std::env::var_os("OTW_TRACE_ONCE").is_some() {
                    eprintln!("[once] thread {thread}: init-once {once:#x} under way on thread {owner}; waiting");
                }
                if !can_finish(memory, owner, thread) {
                    // It cannot go on while this thread waits (it is this
                    // thread, or under it on the CPU): as before, the
                    // initialisation is this thread's too.
                    if std::env::var_os("OTW_TRACE_ONCE").is_some() {
                        eprintln!("[once] thread {thread}: init-once {once:#x} under way on thread {owner}, which cannot go on; initialising here too");
                    }
                    let _ = memory.write_ptr_at(once, (u64::from(thread) << 2) | UNDER_WAY);
                    return Begin::Pending;
                }
                let size = memory.ptr_size() as usize;
                let compare = value.to_le_bytes()[..size].to_vec();
                crate::win32::sync::wait_on_address(ctx, memory, once, compare, u32::MAX);
                if ctx.shared.borrow().sync.waits_for_thread(thread) {
                    return Begin::OffCpu;
                }
            }
        }
    }
}

/// Whether thread `owner`, whose initialisation `thread` would wait for,
/// can get on with it meanwhile: it is another thread, off the CPU (it
/// runs while this one waits), or on a CPU of its own.
fn can_finish(memory: &mut dyn GuestMemory, owner: u32, thread: u32) -> bool {
    owner != thread && (memory.others_running() || memory.waiting_threads().contains(&owner))
}

/// Complete an initialisation (`flags`: ASYNC, INIT_FAILED) with
/// `context`. False when it does not fit: an asynchronous one another
/// thread completed first (`Err(true)`), or bad flags or context.
pub fn complete(ctx: &ApiContext, memory: &mut dyn GuestMemory, once: u64, flags: u32, context: u64) -> Result<(), bool> {
    if flags & !(ASYNC | INIT_FAILED) != 0 || flags == ASYNC | INIT_FAILED || context & STATE != 0 {
        return Err(false);
    }
    let value = memory.read_ptr_at(once).unwrap_or(0);
    if flags & ASYNC != 0 {
        match value & STATE {
            DONE => return Err(true),
            UNDER_WAY_ASYNC => {}
            _ => return Err(false),
        }
    } else if value & STATE != UNDER_WAY {
        return Err(false);
    }
    let _ = memory.write_ptr_at(once, if flags & INIT_FAILED != 0 { 0 } else { context | DONE });
    crate::win32::sync::wake(ctx, once, true);
    Ok(())
}

/// The context a done initialisation keeps (or 0).
pub fn context_of(memory: &mut dyn GuestMemory, once: u64) -> u64 {
    let value = memory.read_ptr_at(once).unwrap_or(0);
    if value & STATE == DONE { value & !STATE } else { 0 }
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// A thread of a 64-bit process, with `others` off the CPU; it comes
    /// off the CPU when it waits (`off`) or runs the others in its wait.
    struct Thread {
        bytes: Vec<u8>,
        id: u32,
        others: Vec<u32>,
        off: bool,
    }
    impl GuestMemory for Thread {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.bytes.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.bytes.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            self.id
        }
        fn waiting_threads(&self) -> Vec<u32> {
            self.others.clone()
        }
        fn suspend_thread(&mut self) -> bool {
            self.off
        }
    }

    fn thread(id: u32, others: &[u32]) -> Thread {
        Thread { bytes: vec![0; 0x100], id, others: others.to_vec(), off: true }
    }

    const ONCE: u64 = 0x40;

    #[test]
    fn a_second_thread_waits_for_the_first_ones_initialisation() {
        // Thread 2 begins, and comes off the CPU in its initialisation
        // (any call it makes may give the CPU up). Thread 3 begins the same
        // one: it must wait, not initialise again (#124: it did, as no
        // other thread ran on a CPU of its own).
        let ctx = ApiContext::default();
        let mut two = thread(2, &[3]);
        assert_eq!(begin(&ctx, &mut two, ONCE, 0), Begin::Pending);
        let mut three = thread(3, &[2]);
        three.bytes = two.bytes.clone();
        assert_eq!(begin(&ctx, &mut three, ONCE, 0), Begin::OffCpu, "waits for thread 2");
        assert_eq!(three.read_ptr_at(ONCE), two.read_ptr_at(ONCE), "and leaves the initialisation to it");

        // Thread 2 completes with a context; thread 3's call, made again,
        // finds it done.
        assert_eq!(complete(&ctx, &mut two, ONCE, 0, 0x1230), Ok(()));
        three.bytes = two.bytes.clone();
        assert_eq!(begin(&ctx, &mut three, ONCE, 0), Begin::Done(0x1230));
        assert_eq!(context_of(&mut three, ONCE), 0x1230);
    }

    #[test]
    fn a_failed_initialisation_is_the_waiting_threads_turn() {
        let ctx = ApiContext::default();
        let mut two = thread(2, &[3]);
        assert_eq!(begin(&ctx, &mut two, ONCE, 0), Begin::Pending);
        assert_eq!(complete(&ctx, &mut two, ONCE, INIT_FAILED, 0), Ok(()));
        let mut three = thread(3, &[2]);
        three.bytes = two.bytes.clone();
        assert_eq!(begin(&ctx, &mut three, ONCE, 0), Begin::Pending);
    }

    #[test]
    fn an_initialisation_its_thread_cannot_finish_is_taken_over() {
        // The initialising thread is under the caller on the CPU (or is
        // the caller): waiting would never end.
        let ctx = ApiContext::default();
        let mut two = thread(2, &[]);
        assert_eq!(begin(&ctx, &mut two, ONCE, 0), Begin::Pending);
        let mut three = thread(3, &[]);
        three.bytes = two.bytes.clone();
        assert_eq!(begin(&ctx, &mut three, ONCE, 0), Begin::Pending);
        assert_eq!(begin(&ctx, &mut three, ONCE, 0), Begin::Pending, "its own");
    }

    #[test]
    fn check_only_and_async() {
        let ctx = ApiContext::default();
        let mut two = thread(2, &[3]);
        assert_eq!(begin(&ctx, &mut two, ONCE, CHECK_ONLY), Begin::NotDone);
        assert_eq!(two.read_ptr_at(ONCE), Some(0), "a check changes nothing");
        assert_eq!(begin(&ctx, &mut two, ONCE, ASYNC), Begin::Pending);
        let mut three = thread(3, &[2]);
        three.bytes = two.bytes.clone();
        assert_eq!(begin(&ctx, &mut three, ONCE, ASYNC), Begin::Pending, "asynchronous: both may");
        assert_eq!(begin(&ctx, &mut three, ONCE, 0), Begin::Invalid);
        assert_eq!(complete(&ctx, &mut three, ONCE, ASYNC, 0x50), Ok(()));
        two.bytes = three.bytes.clone();
        assert_eq!(complete(&ctx, &mut two, ONCE, ASYNC, 0x60), Err(true), "the first completion wins");
        assert_eq!(begin(&ctx, &mut two, ONCE, CHECK_ONLY), Begin::Done(0x50));
        assert_eq!(begin(&ctx, &mut two, ONCE, CHECK_ONLY | ASYNC), Begin::Invalid);
        assert_eq!(complete(&ctx, &mut two, ONCE, 0, 3), Err(false), "a context's low bits are the state's");
    }
}
