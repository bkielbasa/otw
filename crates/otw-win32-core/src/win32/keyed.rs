//! NT keyed events (`NtCreateKeyedEvent`, `NtWaitForKeyedEvent`,
//! `NtReleaseKeyedEvent`): Windows XP's way for a thread to sleep on a
//! key (any address) until another thread releases that key.
//!
//! Rust's `parking_lot` falls back to them when it finds no
//! `WaitOnAddress`, and stops the program when it finds neither.
//!
//! On Windows a release waits until a thread waits on the key (they meet).
//! Here a release that finds nobody waiting is kept for the key, and the
//! next wait on it takes it at once: the thread that waits gets past its
//! wait exactly as when they meet, and the releasing thread never blocks
//! (which is what `parking_lot` expects anyway: it releases only a key a
//! thread is parked on, or about to be).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const STATUS_SUCCESS: u32 = 0;
const STATUS_TIMEOUT: u32 = 0x102;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtCreateKeyedEvent" | "ZwCreateKeyedEvent" | "NtWaitForKeyedEvent" | "ZwWaitForKeyedEvent"
        | "NtReleaseKeyedEvent" | "ZwReleaseKeyedEvent" => 4,
        "NtOpenKeyedEvent" | "ZwOpenKeyedEvent" => 3,
        _ => return None,
    })
}

/// The keyed events of a process and the releases kept for their keys.
#[derive(Debug, Default)]
pub struct State {
    /// The keyed event each handle names, by handle: an event is known by
    /// its first handle's number, and DuplicateHandle gives another
    /// handle to it (#335).
    events: std::collections::HashMap<u32, u32>,
    /// Releases no thread has taken yet, by (event, key).
    released: std::collections::HashMap<(u32, u64), u32>,
}

/// DuplicateHandle of a keyed event in its process: a handle of its own
/// to the same event (#335). None if `handle` is no keyed event.
pub fn duplicate(ctx: &ApiContext, handle: u32) -> Option<u32> {
    let mut shared = ctx.shared.borrow_mut();
    let event = *shared.keyed.events.get(&handle)?;
    let copy = shared.alloc_handle();
    shared.keyed.events.insert(copy, event);
    Some(copy)
}

/// Whether `handle` is a keyed event's handle in this state (#1383).
pub fn is_event(state: &State, handle: u32) -> bool {
    state.events.contains_key(&handle)
}

/// CloseHandle of a keyed event's handle. Whether it was one; the event
/// goes (with the releases kept for it) with its last handle.
pub fn close(ctx: &ApiContext, handle: u32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let keyed = &mut shared.keyed;
    let Some(event) = keyed.events.remove(&handle) else {
        return false;
    };
    if !keyed.events.values().any(|&e| e == event) {
        keyed.released.retain(|&(e, _), _| e != event);
    }
    true
}

/// The milliseconds a native timeout (`LARGE_INTEGER*`: none waits for
/// ever, a negative one is relative in 100 ns units) stands for.
fn timeout_ms(memory: &mut dyn GuestMemory, at: u32) -> u32 {
    if at == 0 {
        return u32::MAX;
    }
    let timeout = memory.read_u64(at).unwrap_or(0) as i64;
    if timeout < 0 {
        ((-timeout as u64).div_ceil(10_000)).min(u64::from(u32::MAX - 1)) as u32
    } else {
        // An absolute time: the subsystem's clock does not reach it here.
        0
    }
}

/// The wake-up key a thread waiting on `key` sleeps on.
fn wake_key(key: u64) -> u32 {
    (key as u32).max(1)
}

/// The keyed event `handle` names, if it is one.
fn event_of(ctx: &ApiContext, handle: u32) -> Option<u32> {
    // A null handle is Windows' own keyed event (\KernelObjects\
    // CritSecOutOfMemoryEvent), there for every process.
    if handle == 0 {
        return Some(0);
    }
    ctx.shared.borrow().keyed.events.get(&handle).copied()
}

/// Take a release kept for (event, key), if there is one.
fn take(ctx: &ApiContext, event: u32, key: u64) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let released = &mut shared.keyed.released;
    match released.get_mut(&(event, key)) {
        Some(count) => {
            *count -= 1;
            if *count == 0 {
                released.remove(&(event, key));
            }
            true
        }
        None => false,
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let done = |status: u32| Some(ApiOutcome::wide(u64::from(status), count));
    let name = name.replacen("Zw", "Nt", 1);
    match name.as_str() {
        // (&handle, access, attributes, flags) and (&handle, access,
        // attributes): a keyed event of the process's own (named ones are
        // not shared with other processes).
        "NtCreateKeyedEvent" | "NtOpenKeyedEvent" => {
            if p(0) == 0 {
                return done(STATUS_ACCESS_VIOLATION);
            }
            if name == "NtCreateKeyedEvent" && p(3) != 0 {
                return done(STATUS_INVALID_PARAMETER);
            }
            let handle = {
                let mut shared = ctx.shared.borrow_mut();
                let handle = shared.alloc_handle();
                shared.keyed.events.insert(handle, handle);
                handle
            };
            let _ = memory.write_ptr(p(0), u64::from(handle));
            done(STATUS_SUCCESS)
        }
        // (event, key, alertable, &timeout).
        "NtWaitForKeyedEvent" => {
            let key = arg(1);
            let Some(event) = event_of(ctx, p(0)) else {
                return done(STATUS_INVALID_HANDLE);
            };
            let timeout = timeout_ms(memory, p(3));
            loop {
                if take(ctx, event, key) {
                    return done(STATUS_SUCCESS);
                }
                if timeout == 0 {
                    return done(STATUS_TIMEOUT);
                }
                match crate::win32::sync::nap(ctx, memory, wake_key(key), timeout) {
                    // A release for this key, or for another one that
                    // shares its wake-up key: look again.
                    crate::win32::sync::Nap::Woken => {
                        if take(ctx, event, key) {
                            return done(STATUS_SUCCESS);
                        }
                        // No other thread could release it: the wait ends,
                        // as the subsystem's waits do then. (A thread under
                        // this one on the host stack still could, once it
                        // returns: #274.)
                        if crate::win32::sync::alone(memory) {
                            return done(STATUS_SUCCESS);
                        }
                    }
                    crate::win32::sync::Nap::Timeout => return done(STATUS_TIMEOUT),
                    // The call is made again when the thread runs next.
                    crate::win32::sync::Nap::OffCpu => return done(STATUS_SUCCESS),
                }
            }
        }
        // (event, key, alertable, &timeout): the release is kept for the
        // key until a thread waits on it.
        "NtReleaseKeyedEvent" => {
            let key = arg(1);
            let Some(event) = event_of(ctx, p(0)) else {
                return done(STATUS_INVALID_HANDLE);
            };
            *ctx.shared.borrow_mut().keyed.released.entry((event, key)).or_default() += 1;
            crate::win32::sync::wake(ctx, wake_key(key), false);
            done(STATUS_SUCCESS)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;
    use crate::win32::nt6::testing::{x64, Sparse};

    fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u32 {
        super::call(ctx, memory, name, args).unwrap().wide.unwrap() as u32
    }

    fn create(ctx: &ApiContext, memory: &mut Sparse) -> u64 {
        assert_eq!(call(ctx, memory, "NtCreateKeyedEvent", &[0x100, 0xC000_0000, 0, 0]), STATUS_SUCCESS);
        let handle = memory.read_u64(0x100).unwrap();
        assert_ne!(handle, 0);
        handle
    }

    /// A relative timeout of `ms` at 0x200, for the calls' last argument.
    fn timeout(memory: &mut Sparse, ms: i64) -> u64 {
        memory.write_u64(0x200, (-ms * 10_000) as u64).unwrap();
        0x200
    }

    #[test]
    fn a_release_is_taken_by_the_next_wait_on_its_key() {
        let (ctx, mut memory) = x64();
        let event = create(&ctx, &mut memory);
        let zero = timeout(&mut memory, 0);
        // Nothing released yet: a wait that may not sleep times out.
        assert_eq!(call(&ctx, &mut memory, "NtWaitForKeyedEvent", &[event, 0x5000, 0, zero]), STATUS_TIMEOUT);
        assert_eq!(call(&ctx, &mut memory, "NtReleaseKeyedEvent", &[event, 0x5000, 0, 0]), STATUS_SUCCESS);
        // Another key's wait does not take it.
        assert_eq!(call(&ctx, &mut memory, "NtWaitForKeyedEvent", &[event, 0x6000, 0, zero]), STATUS_TIMEOUT);
        assert_eq!(call(&ctx, &mut memory, "NtWaitForKeyedEvent", &[event, 0x5000, 0, zero]), STATUS_SUCCESS);
        // Each release is taken once.
        assert_eq!(call(&ctx, &mut memory, "NtWaitForKeyedEvent", &[event, 0x5000, 0, zero]), STATUS_TIMEOUT);
    }

    #[test]
    fn keys_are_whole_64_bit_addresses() {
        let (ctx, mut memory) = x64();
        let event = create(&ctx, &mut memory);
        let zero = timeout(&mut memory, 0);
        call(&ctx, &mut memory, "NtReleaseKeyedEvent", &[event, 0x1_0000_5000, 0, 0]);
        assert_eq!(call(&ctx, &mut memory, "NtWaitForKeyedEvent", &[event, 0x5000, 0, zero]), STATUS_TIMEOUT);
        assert_eq!(call(&ctx, &mut memory, "NtWaitForKeyedEvent", &[event, 0x1_0000_5000, 0, zero]), STATUS_SUCCESS);
    }

    #[test]
    fn handles_that_are_no_keyed_events_are_refused() {
        let (ctx, mut memory) = x64();
        create(&ctx, &mut memory);
        assert_eq!(call(&ctx, &mut memory, "NtReleaseKeyedEvent", &[0x1234, 0x5000, 0, 0]), STATUS_INVALID_HANDLE);
        assert_eq!(call(&ctx, &mut memory, "NtWaitForKeyedEvent", &[0x1234, 0x5000, 0, 0]), STATUS_INVALID_HANDLE);
        // Windows' own (a null handle) is there.
        assert_eq!(call(&ctx, &mut memory, "NtReleaseKeyedEvent", &[0, 0x5000, 0, 0]), STATUS_SUCCESS);
        assert_eq!(call(&ctx, &mut memory, "NtWaitForKeyedEvent", &[0, 0x5000, 0, 0]), STATUS_SUCCESS);
        assert_eq!(call(&ctx, &mut memory, "NtCreateKeyedEvent", &[0, 0, 0, 0]), STATUS_ACCESS_VIOLATION);
    }

    /// Thread 2 waits and comes off the CPU; thread 1 releases its key.
    struct TwoThreads {
        memory: Sparse,
        thread: u32,
    }
    impl GuestMemory for TwoThreads {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
        fn waiting_threads(&self) -> Vec<u32> {
            vec![2]
        }
        fn suspend_thread(&mut self) -> bool {
            self.thread == 2
        }
    }

    #[test]
    fn a_waiting_thread_comes_off_the_cpu_until_its_key_is_released() {
        let (ctx, memory) = x64();
        let mut threads = TwoThreads { memory, thread: 1 };
        let at = 0x100u32;
        assert_eq!(super::call(&ctx, &mut threads, "NtCreateKeyedEvent", &[at.into(), 0, 0, 0]).unwrap().wide, Some(0));
        let event = threads.read_u64(at).unwrap();
        threads.thread = 2;
        super::call(&ctx, &mut threads, "NtWaitForKeyedEvent", &[event, 0x7000, 0, 0]);
        assert!(ctx.shared.borrow().sync.waits_for_thread(2), "thread 2 waits off the CPU");
        threads.thread = 1;
        super::call(&ctx, &mut threads, "NtReleaseKeyedEvent", &[event, 0x7000, 0, 0]);
        // Thread 2 makes its call again and gets past it.
        threads.thread = 2;
        assert_eq!(super::call(&ctx, &mut threads, "NtWaitForKeyedEvent", &[event, 0x7000, 0, 0]).unwrap().wide, Some(0));
        assert!(ctx.shared.borrow().keyed.released.is_empty());
    }

    /// Thread 2 run nested inside a call of thread 1, at a callback level
    /// (it cannot come off the CPU); the process stops after a while.
    struct Nested {
        memory: Sparse,
        stop_after: std::time::Instant,
    }
    impl GuestMemory for Nested {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            2
        }
        fn threads_beneath(&self) -> Vec<u32> {
            vec![1]
        }
        fn stopping(&self) -> bool {
            std::time::Instant::now() >= self.stop_after
        }
    }

    #[test]
    fn a_wait_whose_releaser_is_beneath_on_the_host_stack_does_not_succeed() {
        // #274: thread 1, under thread 2 on the host stack, may still
        // release the key once thread 2 returns: thread 2's endless wait
        // must not end in success with nothing released.
        let (ctx, mut memory) = x64();
        let event = create(&ctx, &mut memory);
        let stop_after = std::time::Instant::now() + std::time::Duration::from_millis(200);
        let mut nested = Nested { memory, stop_after };
        let status = super::call(&ctx, &mut nested, "NtWaitForKeyedEvent", &[event, 0x5000, 0, 0]).unwrap().wide;
        assert_ne!(status, Some(u64::from(STATUS_SUCCESS)), "it succeeded with nothing released");
    }

    #[test]
    fn parking_lot_finds_keyed_events_in_ntdll() {
        // parking_lot_core: GetModuleHandleA("ntdll.dll"), then
        // GetProcAddress of the three functions.
        for name in ["NtCreateKeyedEvent", "NtReleaseKeyedEvent", "NtWaitForKeyedEvent"] {
            let import = crate::kernel::pe::ImportName::ByName(name.into());
            assert!(crate::win32::has_implementation("ntdll.dll", &import), "{name}");
        }
    }
}
