//! Calls that need nothing of the process's state — the clocks, a time
//! conversion, random bytes — answered without the process's lock (#102).
//!
//! Every call a program makes takes its process's lock. Firefox makes tens
//! of thousands a second that touch nothing of the process (`timeGetTime`,
//! `GetSystemTime`, `SystemTimeToFileTime`, `ProcessPrng`: a quarter of its
//! main process's calls during its first run), and each one that found the
//! lock held waited for it. The bare-metal kernel answers these with the
//! lock not taken, from the thread that made the call: they read the
//! machine's clock, and read or write only the caller's own memory,
//! through [`Memory`] (which answers only for memory the call may touch
//! without the lock: the thread's own stack). Whatever they cannot do so
//! (another place in memory, a date out of range) goes the usual way,
//! with the lock, and nothing was done yet.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The program's memory, as a call without the lock may use it: `None`
/// where it may not (the call then goes the usual way).
pub trait Memory {
    fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>>;
    fn write(&mut self, va: u64, bytes: &[u8]) -> Option<()>;
}

/// The calls answered without the lock.
const CALLS: &[&str] = &[
    "timeGetTime",
    "GetTickCount",
    "GetTickCount64",
    "GetSystemTimeAsFileTime",
    "GetSystemTimePreciseAsFileTime",
    "GetSystemTime",
    "SystemTimeToFileTime",
    "ProcessPrng",
    // Only when no thread waits on the address (`wake_by_address`).
    "WakeByAddressSingle",
    "WakeByAddressAll",
    // The C runtime's heap: with the heap's own lock (`heap_call`).
    "malloc",
    "free",
];

/// The DLLs those come from (a program's own DLL of the same name is not
/// one: its imports are bound to its code, not to the system).
fn system_dll(dll: &str) -> bool {
    let dll = dll.to_ascii_lowercase();
    dll.starts_with("api-ms-win-")
        || ["kernel32.dll", "kernelbase.dll", "winmm.dll", "bcryptprimitives.dll", "ntdll.dll", "msvcrt.dll", "ucrtbase.dll"].contains(&dll.as_str())
}

/// Whether `dll!name` is answered without the lock (for a 64-bit program).
pub fn handles(dll: &str, name: &str) -> bool {
    CALLS.contains(&name) && system_dll(dll)
}

/// The threads of a process waiting for a wake-up on an address
/// (`WaitOnAddress`, a condition variable), counted by the address's
/// bucket: what `WakeByAddressSingle`/`All` look at without the lock. A
/// wake-up with no thread waiting on its bucket wakes no one, and is
/// answered at once (on Windows too it is lost); one that may have a
/// thread to wake goes the usual way. Firefox makes ~10,000 of these calls
/// a second, most with no one waiting (#102).
///
/// No wake-up is missed: a waiter is counted (`enter`) before it last
/// looks at its address's value and goes to sleep, and a waker changes
/// the value before it looks at the count, so either the waiter sees the
/// new value or the waker sees the waiter (both in sequentially
/// consistent order).
pub struct AddressWaiters([std::sync::atomic::AtomicU32; 256]);

impl Default for AddressWaiters {
    fn default() -> Self {
        Self([const { std::sync::atomic::AtomicU32::new(0) }; 256])
    }
}

impl core::fmt::Debug for AddressWaiters {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("AddressWaiters")
    }
}

impl AddressWaiters {
    fn bucket(&self, address: u64) -> &std::sync::atomic::AtomicU32 {
        // (Addresses of locks are 4- or 8-aligned: the bits above.)
        &self.0[((address >> 2) ^ (address >> 10)) as usize % self.0.len()]
    }

    /// A thread waits on `address` (from before its last look at it).
    pub fn enter(&self, address: u64) {
        self.bucket(address).fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// It no longer does.
    pub fn leave(&self, address: u64) {
        let bucket = self.bucket(address);
        let mut n = bucket.load(std::sync::atomic::Ordering::SeqCst);
        while n > 0 {
            match bucket.compare_exchange_weak(n, n - 1, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst) {
                Ok(_) => break,
                Err(now) => n = now,
            }
        }
    }

    /// Whether a thread may be waiting on `address`.
    pub fn any(&self, address: u64) -> bool {
        self.bucket(address).load(std::sync::atomic::Ordering::SeqCst) != 0
    }
}

/// `WakeByAddressSingle`/`WakeByAddressAll(address)` without the lock:
/// Some(0) when no thread waits on the address (nothing to do), None when
/// one may (the usual way, with the lock).
pub fn wake_by_address(name: &str, args: &[u64], waiters: &AddressWaiters) -> Option<u64> {
    if !matches!(name, "WakeByAddressSingle" | "WakeByAddressAll") {
        return None;
    }
    // The caller's store of the new value before the look at the count
    // (on x86 a store may otherwise wait in the store buffer past a later
    // load, as in Dekker's algorithm).
    std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
    // (Keyed as the subsystem keys waits: the low 32 bits.)
    (!waiters.any(*args.first()? as u32 as u64)).then_some(0)
}

/// `malloc(size)` and `free(block)` of a 64-bit program's C runtime
/// (MSVCRT's, the UCRT's) on the process's heap, with the heap's own lock
/// rather than the process's (#203): VLC makes about 180,000 of them in 5
/// seconds of a 1080p video, each 2-3 us of vlc.exe's lock and a chance
/// to queue behind a long call (a `SwapBuffers`). None: the usual way,
/// with the process's lock (nothing was done): a heap with no free block
/// big enough (that way grows it), a block it did not give out.
pub fn heap_call(name: &str, args: &[u64], heap: &crate::win32::GuestHeap) -> Option<u64> {
    let arg = *args.first()?;
    match name {
        "malloc" => heap.alloc(u32::try_from(arg).ok()?).map(u64::from),
        "free" if arg == 0 => Some(0),
        "free" => heap.free(u32::try_from(arg).ok()?).then_some(0),
        _ => None,
    }
}

/// What an import is, for the calls answered without the lock, kept as a
/// byte a thread may read without the lock: [`UNKNOWN`] until looked at,
/// [`NOT_HANDLED`], or one of these calls (see [`code`], [`name_of`]).
pub const UNKNOWN: u8 = 0;
pub const NOT_HANDLED: u8 = 0xFF;

/// The code of an import described as `dll!name` as it resolves
/// (`SystemCalls::describe`). Calls made through `GetProcAddress` reach
/// the subsystem through a thunk of its own (`OTW_DYNAMIC!slotN`) whose
/// name says nothing until resolved. Firefox's main process makes most of
/// its clock calls that way (`timeGetTime` is in none of its import
/// tables), and every one of them took the lock (#102).
pub fn code(described: &str) -> u8 {
    let Some((dll, name)) = described.rsplit_once('!') else { return NOT_HANDLED };
    match CALLS.iter().position(|&call| call == name) {
        Some(index) if system_dll(dll) => index as u8 + 1,
        _ => NOT_HANDLED,
    }
}

/// The call a [`code`] stands for (None: unknown, or not one of them).
pub fn name_of(code: u8) -> Option<&'static str> {
    CALLS.get((code as usize).checked_sub(1)?).copied()
}

/// A SYSTEMTIME as a FILETIME, None for a date Windows refuses (year
/// 1601-30827, month 1-12, day 1-31).
pub fn system_time_to_filetime(bytes: &[u8]) -> Option<u64> {
    let f = |i: usize| u16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]) as i64;
    let (year, month, day) = (f(0), f(1), f(3));
    if !(1601..=30827).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let secs = days * 86400 + f(4) * 3600 + f(5) * 60 + f(6);
    Some(((secs + 11_644_473_600) as u64) * 10_000_000 + f(7) as u64 * 10_000)
}

/// The most random bytes one call asks for without the lock.
const RANDOM_MAX: usize = 4096;

/// Answer `name(args)` (a 64-bit program's call: the value for RAX), or
/// None: the call goes the usual way, with the lock (nothing was done).
pub fn call(name: &str, args: &[u64], memory: &mut dyn Memory) -> Option<u64> {
    let arg = |i: usize| args.get(i).copied();
    match name {
        "timeGetTime" | "GetTickCount" => Some(crate::win32::clock::uptime_ms() & 0xFFFF_FFFF),
        "GetTickCount64" => Some(crate::win32::clock::uptime_ms()),
        "GetSystemTimeAsFileTime" | "GetSystemTimePreciseAsFileTime" => {
            memory.write(arg(0)?, &crate::win32::clock::now_filetime().to_le_bytes())?;
            Some(0)
        }
        "GetSystemTime" => {
            let now = crate::win32::clock::SystemTime::of_us(crate::win32::clock::now_us());
            memory.write(arg(0)?, &now.to_bytes())?;
            Some(0)
        }
        "SystemTimeToFileTime" => {
            let bytes = memory.read(arg(0)?, 16)?;
            // (A date it refuses sets the last error: the usual way.)
            let value = system_time_to_filetime(&bytes)?;
            memory.write(arg(1)?, &value.to_le_bytes())?;
            Some(1)
        }
        "ProcessPrng" => {
            let (buffer, length) = (arg(0)?, arg(1)? as usize);
            if length > RANDOM_MAX {
                return None;
            }
            let mut bytes = vec![0u8; length];
            crate::win32::nt::fill_random(&mut bytes, buffer as u32);
            memory.write(buffer, &bytes)?;
            Some(1)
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
    use std::collections::BTreeMap;

    /// Memory the call may use from `start` (to 0x10000), like a thread's
    /// stack; elsewhere it may not.
    struct Stack(BTreeMap<u64, u8>, u64);

    impl Memory for Stack {
        fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
            (va >= self.1 && va + len as u64 <= 0x10000).then(|| (0..len as u64).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
            if va < self.1 || va + bytes.len() as u64 > 0x10000 {
                return None;
            }
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u64, b);
            }
            Some(())
        }
    }

    impl Stack {
        fn u64(&mut self, va: u64) -> u64 {
            u64::from_le_bytes(self.read(va, 8).unwrap().try_into().unwrap())
        }
    }

    #[test]
    fn only_system_calls_that_touch_nothing_of_the_process_go_without_the_lock() {
        assert!(handles("WINMM.dll", "timeGetTime"));
        assert!(handles("api-ms-win-core-sysinfo-l1-2-0.dll", "GetSystemTimeAsFileTime"));
        assert!(handles("bcryptprimitives.dll", "ProcessPrng"));
        assert!(!handles("KERNEL32.dll", "PeekMessageW"));
        // A wake-up only through `wake_by_address`, which knows who waits.
        let mut memory = Stack(BTreeMap::new(), 0x8000);
        assert_eq!(call("WakeByAddressSingle", &[0x9000], &mut memory), None);
        assert!(!handles("mozglue.dll", "GetTickCount"));
    }

    #[test]
    fn the_c_runtimes_heap_calls_go_without_the_lock_on_the_heaps_own() {
        assert!(handles("msvcrt.dll", "malloc") && handles("msvcrt.dll", "free"));
        assert!(handles("ucrtbase.dll", "malloc") && handles("api-ms-win-crt-heap-l1-1-0.dll", "free"));
        assert!(!handles("msvcrt.dll", "realloc"), "realloc copies the block: the usual way");
        assert!(!handles("libvlccore.dll", "malloc"), "a program's own malloc");
        assert_eq!(name_of(super::code("msvcrt.dll!malloc")), Some("malloc"));
        let heap = crate::win32::GuestHeap::default();
        // The subsystem's view of the process's heap (under its lock) and
        // the kernel's (without it) are the same heap.
        let kernel = heap.same();
        let block = heap_call("malloc", &[100], &kernel).expect("a block");
        assert_eq!(heap.size_of(block as u32), Some(112), "rounded to 16 bytes, seen by the subsystem");
        assert_eq!(heap_call("free", &[block], &kernel), Some(0));
        assert_eq!(heap.size_of(block as u32), None);
        // free(NULL): nothing to do. A block it did not give out, or
        // freed already: the usual way (which says nothing either).
        assert_eq!(heap_call("free", &[0], &kernel), Some(0));
        assert_eq!(heap_call("free", &[block], &kernel), None);
        assert_eq!(heap_call("free", &[0x1_0000_0000], &kernel), None);
        // Too big for the free space: the usual way, which grows the heap.
        assert_eq!(heap_call("malloc", &[u64::from(u32::MAX)], &kernel), None);
        assert_eq!(heap_call("malloc", &[1 << 40], &kernel), None);
        assert_eq!(heap_call("realloc", &[0, 16], &kernel), None);
        // A copy (another process's state made from this one's) is not
        // the same heap.
        let copy = heap.clone();
        let mine = heap.alloc(32).unwrap();
        assert_eq!(copy.size_of(mine), None);
        // A reset heap is the kernel's too.
        heap.reset();
        assert_eq!(kernel.size_of(mine), None);
    }

    #[test]
    fn heap_calls_from_threads_at_once_give_out_each_block_once() {
        // The heap's own lock: threads allocating and freeing at the same
        // time (VLC's decoder threads) never get the same block.
        let heap = crate::win32::GuestHeap::default();
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let heap = heap.same();
                std::thread::spawn(move || {
                    let mut mine = Vec::new();
                    for round in 0..2000u64 {
                        mine.push(heap_call("malloc", &[16 + round % 64], &heap).unwrap());
                        if round % 3 == 0 {
                            let block = mine.swap_remove(0);
                            assert_eq!(heap_call("free", &[block], &heap), Some(0));
                        }
                    }
                    mine
                })
            })
            .collect();
        let mut all: Vec<u64> = threads.into_iter().flat_map(|t| t.join().unwrap()).collect();
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), count, "no block given out twice");
        assert_eq!(heap.blocks().len(), count);
    }

    #[test]
    fn a_wake_up_no_thread_waits_for_needs_no_lock() {
        let waiters = AddressWaiters::default();
        assert_eq!(wake_by_address("WakeByAddressSingle", &[0x1000], &waiters), Some(0));
        assert_eq!(wake_by_address("WakeByAddressAll", &[0x1000], &waiters), Some(0));
        // A thread waits on it: the usual way (it has someone to wake).
        waiters.enter(0x1000);
        assert_eq!(wake_by_address("WakeByAddressSingle", &[0x1000], &waiters), None);
        assert_eq!(wake_by_address("WakeByAddressAll", &[0x1000], &waiters), None);
        // Other calls, or no argument: never here.
        assert_eq!(wake_by_address("WakeAllConditionVariable", &[0x2000], &waiters), None);
        assert_eq!(wake_by_address("WakeByAddressSingle", &[], &waiters), None);
        waiters.leave(0x1000);
        assert_eq!(wake_by_address("WakeByAddressSingle", &[0x1000], &waiters), Some(0));
        // (Leaving more often than entering does not wrap around.)
        waiters.leave(0x1000);
        assert!(!waiters.any(0x1000));
        // Addresses next to each other are told apart.
        waiters.enter(0x1000);
        assert!(!waiters.any(0x1004) && !waiters.any(0x1008));
        // A waiter is keyed by the address's low 32 bits, as the
        // subsystem keys waits: a wake-up of the full address finds it.
        assert_eq!(wake_by_address("WakeByAddressSingle", &[0x7_0000_1000], &waiters), None);
    }

    #[test]
    fn an_import_is_known_by_what_it_resolves_to() {
        // A thunk GetProcAddress handed out is described as the function
        // behind it (timeGetTime from winmm.dll, loaded late by xul.dll).
        let code = super::code("winmm.dll!timeGetTime");
        assert_eq!(name_of(code), Some("timeGetTime"));
        assert_eq!(name_of(super::code("api-ms-win-core-sysinfo-l1-1-0.dll!GetSystemTime")), Some("GetSystemTime"));
        for described in ["OTW_DYNAMIC!slot7", "KERNEL32.dll!PeekMessageW", "mozglue.dll!GetTickCount", "no separator"] {
            assert_eq!(super::code(described), NOT_HANDLED, "{described}");
        }
        assert_eq!(name_of(NOT_HANDLED), None);
        assert_eq!(name_of(UNKNOWN), None);
    }

    #[test]
    fn the_clocks_answer_as_the_usual_calls_do() {
        let mut memory = Stack(BTreeMap::new(), 0x8000);
        let ticks = call("GetTickCount64", &[], &mut memory).unwrap();
        assert!(ticks.abs_diff(crate::win32::clock::uptime_ms()) < 1000);
        assert_eq!(call("timeGetTime", &[], &mut memory).unwrap() >> 32, 0);
        assert_eq!(call("GetSystemTimeAsFileTime", &[0x9000], &mut memory), Some(0));
        let filetime = memory.u64(0x9000);
        assert!(filetime.abs_diff(crate::win32::clock::now_filetime()) < 10_000_000 * 5);
        // GetSystemTime, then SystemTimeToFileTime of it: the same moment
        // (to the millisecond SYSTEMTIME keeps).
        assert_eq!(call("GetSystemTime", &[0x9100], &mut memory), Some(0));
        assert_eq!(call("SystemTimeToFileTime", &[0x9100, 0x9200], &mut memory), Some(1));
        assert!(memory.u64(0x9200).abs_diff(filetime) < 10_000_000 * 5);
    }

    #[test]
    fn a_date_or_a_place_it_may_not_use_goes_the_usual_way_untouched() {
        let mut memory = Stack(BTreeMap::new(), 0x8000);
        // 1 January 2000, 00:00:00.000 UTC.
        let date: Vec<u8> = [2000u16, 1, 6, 1, 0, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.write(0x9000, &date);
        assert_eq!(call("SystemTimeToFileTime", &[0x9000, 0x9100], &mut memory), Some(1));
        assert_eq!(memory.u64(0x9100), 125_911_584_000_000_000);
        // Month 13: the usual call sets ERROR_INVALID_PARAMETER.
        memory.write(0x9002, &13u16.to_le_bytes());
        assert_eq!(call("SystemTimeToFileTime", &[0x9000, 0x9200], &mut memory), None);
        assert_eq!(memory.u64(0x9200), 0, "nothing written");
        // Off the stack (a heap buffer): the usual way.
        assert_eq!(call("GetSystemTimeAsFileTime", &[0x1000], &mut memory), None);
        assert_eq!(call("ProcessPrng", &[0x1000, 16], &mut memory), None);
        // Random bytes on the stack; too many: the usual way.
        assert_eq!(call("ProcessPrng", &[0x9300, 32], &mut memory), Some(1));
        assert_ne!(memory.read(0x9300, 32).unwrap(), vec![0; 32]);
        assert_eq!(call("ProcessPrng", &[0x8000, RANDOM_MAX as u64 + 1], &mut memory), None);
        assert_eq!(call("PeekMessageW", &[0, 0, 0, 0], &mut memory), None);
    }
}
