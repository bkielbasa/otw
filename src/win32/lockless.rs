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
    /// Read memory anywhere in the program that is there already (a
    /// string `getenv` is given, a heap block `realloc` copies), through
    /// the page tables only: None where it is not.
    fn read_present(&mut self, _va: u64, _len: usize) -> Option<Vec<u8>> {
        None
    }
    /// Write memory that is there and writable already, all of it or
    /// nothing (None).
    fn write_present(&mut self, _va: u64, _bytes: &[u8]) -> Option<()> {
        None
    }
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
    // The rest of what the C runtime keeps with its heap (#213).
    "realloc",
    "_aligned_malloc",
    "_aligned_free",
    "_errno",
    "getenv",
    // A character to stderr when it goes to the kernel's log (#220).
    "fputc",
];

/// Of [`CALLS`], those answered with the heap (`heap_call`).
pub fn heap_function(name: &str) -> bool {
    matches!(name, "malloc" | "free" | "realloc" | "_aligned_malloc" | "_aligned_free" | "_errno" | "getenv" | "fputc")
}

/// The biggest block `realloc` copies without the lock.
const REALLOC_COPY_MAX: u32 = 4 << 20;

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
///
/// So are the rest of the calls that need only what the C runtime keeps
/// with its heap (#213; VLC makes some 60,000 of them in 5 seconds of
/// video): `realloc` (a block that grows is copied in the program's
/// memory, where it is there already: `memory.read_present`),
/// `_aligned_malloc` and `_aligned_free`, `_errno` of a `thread` that has
/// its block already, and `getenv` of a name asked for before, while the
/// environment has not changed since (`GuestHeap::forget_getenv`).
pub fn heap_call(name: &str, args: &[u64], heap: &crate::win32::GuestHeap, thread: u32, memory: &mut dyn Memory) -> Option<u64> {
    let arg = |i: usize| args.get(i).copied();
    let small = |i: usize| arg(i).and_then(|v| u32::try_from(v).ok());
    match name {
        "malloc" => heap.alloc(small(0)?).map(u64::from),
        "free" if arg(0)? == 0 => Some(0),
        "free" => heap.free(small(0)?).then_some(0),
        "realloc" => {
            let (old, size) = (small(0)?, small(1)?);
            if old == 0 {
                return heap.alloc(size).map(u64::from);
            }
            let old_size = heap.size_of(old)?;
            if size == 0 {
                return heap.free(old).then_some(0);
            }
            if size <= old_size {
                return Some(u64::from(old));
            }
            if old_size > REALLOC_COPY_MAX {
                return None;
            }
            let block = heap.alloc(size)?;
            let copied = memory.read_present(u64::from(old), old_size as usize).and_then(|bytes| memory.write_present(u64::from(block), &bytes));
            if copied.is_none() {
                heap.free(block);
                return None;
            }
            heap.free(old);
            Some(u64::from(block))
        }
        "_aligned_malloc" => heap.aligned_alloc(small(0)?, small(1)?, 0).map(u64::from),
        "_aligned_free" if arg(0)? == 0 => Some(0),
        "_aligned_free" => heap.aligned_free(small(0)?).then_some(0),
        "_errno" => heap.errno_of(thread).map(u64::from),
        "getenv" => {
            // The name, a page at a time (it may end just before a page
            // that is not there).
            let mut at = arg(0)?;
            let mut name = Vec::new();
            loop {
                let chunk = memory.read_present(at, (0x1000 - (at & 0xFFF)) as usize)?;
                match chunk.iter().position(|&b| b == 0) {
                    Some(end) => {
                        name.extend_from_slice(&chunk[..end]);
                        break;
                    }
                    None if name.len() < 32 * 1024 => {
                        name.extend_from_slice(&chunk);
                        at += chunk.len() as u64;
                    }
                    None => return None,
                }
            }
            name.make_ascii_uppercase();
            heap.getenv_answer(&name).map(u64::from)
        }
        // VLC writes its log to stderr a character a call (5,000-21,000
        // in 5 seconds, #220). With no console that goes to the kernel's
        // log, whose lines have a lock of their own: to the stream the
        // subsystem found writes there (`GuestHeap::log_stream`), the
        // character is written as it would be with the lock.
        "fputc" => {
            let file = small(1)?;
            if file == 0 || heap.log_stream() != file {
                return None;
            }
            let c = arg(0)? as u8;
            std::io::Write::write_all(&mut std::io::stderr(), &[c]).ok()?;
            Some(u64::from(c))
        }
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

    /// `heap_call` of thread 1, with no memory but a stack.
    fn on(name: &str, args: &[u64], heap: &crate::win32::GuestHeap) -> Option<u64> {
        heap_call(name, args, heap, 1, &mut Stack(BTreeMap::new(), 0x8000))
    }

    /// The program's memory, there already but for `absent` (pages not
    /// brought in yet, which a call without the lock may not touch).
    struct Program {
        bytes: BTreeMap<u64, u8>,
        absent: core::ops::Range<u64>,
    }

    impl Program {
        fn there(&self, va: u64, len: usize) -> bool {
            va + len as u64 <= self.absent.start || va >= self.absent.end
        }
    }

    impl Memory for Program {
        fn read(&mut self, _va: u64, _len: usize) -> Option<Vec<u8>> {
            None
        }
        fn write(&mut self, _va: u64, _bytes: &[u8]) -> Option<()> {
            None
        }
        fn read_present(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
            self.there(va, len).then(|| (0..len as u64).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_present(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
            if !self.there(va, bytes.len()) {
                return None;
            }
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va + i as u64, b);
            }
            Some(())
        }
    }

    #[test]
    fn fputc_to_stderr_going_to_the_log_goes_without_the_lock_until_that_changes() {
        // VLC writes its log to stderr a character a call (fputc, up to
        // 21,000 in 5 s, each taking vlc.exe's lock, #220). Once the
        // subsystem has written one there and found it goes to the
        // kernel's log (no console, stderr not redirected), the kernel
        // writes the next ones without the lock.
        use crate::kernel::pe::ImportName;
        use crate::win32::ucrt;
        assert!(handles("msvcrt.dll", "fputc") && handles("ucrtbase.dll", "fputc") && !handles("libvlccore.dll", "fputc"));
        let ctx = crate::win32::ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let iob = |m: &mut crate::win32::nt6::testing::Sparse, n: u64| ucrt::call(&ctx, m, "__acrt_iob_func", &[n]).unwrap().wide.unwrap();
        let (stdout, stderr) = (iob(&mut memory, 1), iob(&mut memory, 2));
        let kernel = ctx.shared.borrow().heap.same();
        assert_eq!(on("fputc", &[u64::from(b'x'), stderr], &kernel), None, "not known yet: the usual way");
        ucrt::call(&ctx, &mut memory, "fputc", &[u64::from(b'['), stderr]).unwrap();
        assert_eq!(on("fputc", &[u64::from(b'x'), stderr], &kernel), Some(u64::from(b'x')), "then without the lock");
        assert_eq!(on("fputc", &[0x141, stderr], &kernel), Some(0x41), "as an unsigned char");
        assert_eq!(on("fputc", &[u64::from(b'x'), stdout], &kernel), None, "another stream: the usual way");
        ucrt::call(&ctx, &mut memory, "fputc", &[u64::from(b'o'), stdout]).unwrap();
        assert_eq!(on("fputc", &[u64::from(b'x'), stdout], &kernel), None, "stdout prints each write: not noted");
        // Each change of where stderr goes forgets it.
        let set_std_handle = |m: &mut crate::win32::nt6::testing::Sparse| {
            crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName("SetStdHandle".into()), &[(-12i32) as u32, 0x1234], 0).unwrap()
        };
        let changes: [&dyn Fn(&mut crate::win32::nt6::testing::Sparse); 3] = [
            &|m| drop(set_std_handle(m)),
            &|m| drop(ucrt::call(&ctx, m, "_close", &[7])),
            &|m| drop(ucrt::call(&ctx, m, "fclose", &[stdout])),
        ];
        for (i, change) in changes.iter().enumerate() {
            kernel.set_log_stream(stderr as u32);
            change(&mut memory);
            assert_eq!(on("fputc", &[u64::from(b'x'), stderr], &kernel), None, "change {i}");
        }
        // stderr is a file now (SetStdHandle above): not noted.
        ucrt::call(&ctx, &mut memory, "fputc", &[u64::from(b'x'), stderr]);
        assert_eq!(kernel.log_stream(), 0, "a redirected stderr is not the log");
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
        assert!(handles("msvcrt.dll", "realloc") && handles("ucrtbase.dll", "_aligned_free") && handles("msvcrt.dll", "getenv"));
        assert!(!handles("libvlccore.dll", "malloc"), "a program's own malloc");
        assert_eq!(name_of(super::code("msvcrt.dll!malloc")), Some("malloc"));
        let heap = crate::win32::GuestHeap::default();
        // The subsystem's view of the process's heap (under its lock) and
        // the kernel's (without it) are the same heap.
        let kernel = heap.same();
        let block = on("malloc", &[100], &kernel).expect("a block");
        assert_eq!(heap.size_of(block as u32), Some(112), "rounded to 16 bytes, seen by the subsystem");
        assert_eq!(on("free", &[block], &kernel), Some(0));
        assert_eq!(heap.size_of(block as u32), None);
        // free(NULL): nothing to do. A block it did not give out, or
        // freed already: the usual way (which says nothing either).
        assert_eq!(on("free", &[0], &kernel), Some(0));
        assert_eq!(on("free", &[block], &kernel), None);
        assert_eq!(on("free", &[0x1_0000_0000], &kernel), None);
        // Too big for the free space: the usual way, which grows the heap.
        assert_eq!(on("malloc", &[u64::from(u32::MAX)], &kernel), None);
        assert_eq!(on("malloc", &[1 << 40], &kernel), None);
        assert_eq!(on("realloc", &[0x5000_0000, 16], &kernel), None, "a block it did not give out");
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
    fn realloc_goes_without_the_lock_where_the_block_is_there_already() {
        // VLC's 17,000-33,000 reallocs in 5 seconds of video took
        // vlc.exe's lock (#213): now with the heap's own.
        let heap = crate::win32::GuestHeap::default();
        let mut program = Program { bytes: BTreeMap::new(), absent: 0..0 };
        let realloc = |program: &mut Program, block: u64, size: u64| heap_call("realloc", &[block, size], &heap, 1, program);
        // realloc(NULL, n) is malloc(n).
        let block = realloc(&mut program, 0, 20).expect("a block");
        assert_eq!(heap.size_of(block as u32), Some(32));
        // Smaller, or as big as the block is: the same block.
        assert_eq!(realloc(&mut program, block, 8), Some(block));
        assert_eq!(realloc(&mut program, block, 32), Some(block));
        // Bigger: a new block with the old one's bytes, the old one freed.
        let bytes: Vec<u8> = (1..=32).collect();
        program.write_present(block, &bytes).unwrap();
        let bigger = realloc(&mut program, block, 100).expect("a bigger block");
        assert_ne!(bigger, block);
        assert_eq!(program.read_present(bigger, 32).unwrap(), bytes, "the contents moved");
        assert_eq!(heap.size_of(block as u32), None, "the old block freed");
        assert_eq!(heap.size_of(bigger as u32), Some(112));
        // Where the new block is not there yet: the usual way, and the
        // heap as it was.
        program.absent = bigger + 112..bigger + 0x10_0000;
        let before = heap.blocks();
        assert_eq!(realloc(&mut program, bigger, 500), None);
        assert_eq!(heap.blocks(), before, "nothing was done");
        // realloc(block, 0) frees it.
        assert_eq!(realloc(&mut program, bigger, 0), Some(0));
        assert_eq!(heap.size_of(bigger as u32), None);
    }

    #[test]
    fn aligned_blocks_errno_and_getenv_go_without_the_lock() {
        // _aligned_malloc/_aligned_free, _errno and getenv took vlc.exe's
        // lock 40,000-80,000 times in 5 seconds (#213): what they need is
        // kept with the heap now, and the subsystem keeps it there too.
        let heap = crate::win32::GuestHeap::default();
        let mut program = Program { bytes: BTreeMap::new(), absent: 0..0 };
        let aligned = heap_call("_aligned_malloc", &[100, 64], &heap, 1, &mut program).expect("a block");
        assert_eq!(aligned % 64, 0);
        let (base, left) = heap.aligned_block(aligned as u32).unwrap();
        assert!(left >= 100 && base <= aligned as u32);
        assert_eq!(heap_call("_aligned_free", &[aligned], &heap, 1, &mut program), Some(0));
        assert_eq!(heap.size_of(base), None, "its block freed");
        assert_eq!(heap_call("_aligned_free", &[aligned], &heap, 1, &mut program), None, "not one it gave: the usual way");
        assert_eq!(heap_call("_aligned_free", &[0], &heap, 1, &mut program), Some(0));
        // _errno: the thread's block once the subsystem has made it.
        assert_eq!(heap_call("_errno", &[], &heap, 7, &mut program), None, "made the usual way first");
        heap.set_errno_of(7, Some(0x4000));
        assert_eq!(heap_call("_errno", &[], &heap, 7, &mut program), Some(0x4000));
        assert_eq!(heap_call("_errno", &[], &heap, 8, &mut program), None, "another thread's");
        // getenv: a name answered before (any case), until the
        // environment changes.
        program.write_present(0x9000, b"Path\0").unwrap();
        assert_eq!(heap_call("getenv", &[0x9000], &heap, 1, &mut program), None, "not asked for yet");
        heap.note_getenv(b"PATH".to_vec(), 0x7000);
        heap.note_getenv(b"NOPE".to_vec(), 0);
        assert_eq!(heap_call("getenv", &[0x9000], &heap, 1, &mut program), Some(0x7000));
        program.write_present(0x9100, b"nope\0").unwrap();
        assert_eq!(heap_call("getenv", &[0x9100], &heap, 1, &mut program), Some(0), "not set");
        // A name across a page that is not there: the usual way.
        program.write_present(0xAFFE, b"PA").unwrap();
        program.absent = 0xB000..0xC000;
        assert_eq!(heap_call("getenv", &[0xAFFE], &heap, 1, &mut program), None);
        heap.forget_getenv();
        assert_eq!(heap_call("getenv", &[0x9000], &heap, 1, &mut program), None, "the environment changed");
        // A reset heap (a new program) keeps none of it.
        heap.note_getenv(b"PATH".to_vec(), 0x7000);
        heap.reset();
        assert_eq!(heap.errno_of(7), None);
        assert_eq!(heap_call("getenv", &[0x9000], &heap, 1, &mut program), None);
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
                        mine.push(on("malloc", &[16 + round % 64], &heap).unwrap());
                        if round % 3 == 0 {
                            let block = mine.swap_remove(0);
                            assert_eq!(on("free", &[block], &heap), Some(0));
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
