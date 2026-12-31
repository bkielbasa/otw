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
    // UTF-8 to UTF-16 in the program's memory, where it is there (#256).
    "MultiByteToWideChar",
    // A debug string: nothing to do but print it, if OTW prints them.
    "OutputDebugStringA",
    "OutputDebugStringW",
    // A barrier on the processors (the kernel's, not the process's state).
    "FlushProcessWriteBuffers",
    // ── #2372 (`pure`): each reads the machine's clock or the caller's
    // memory and nothing of the process. ──
    // The microseconds since the machine started (`clock::uptime_us`,
    // one clock for every process, no state of this one), written to
    // the caller's LARGE_INTEGER where it is there and writable; NULL
    // or a place not there goes the usual way.
    "QueryPerformanceCounter",
    "RtlQueryPerformanceCounter",
    // A constant (a million a second), written the same way.
    "QueryPerformanceFrequency",
    // Both of the above for NTDLL's caller; a NULL counter (its
    // STATUS_ACCESS_VIOLATION) goes the usual way.
    "NtQueryPerformanceCounter",
    // The wall clock (`clock::now_filetime`: the kernel's, or the
    // host's) as a FILETIME to the caller's memory; a place that cannot
    // be written (the call's STATUS_ACCESS_VIOLATION) the usual way.
    "NtQuerySystemTime",
    // The uptime in 100 ns (`clock::uptime_ms`), written the same way.
    "QueryUnbiasedInterruptTime",
    "QueryUnbiasedInterruptTimePrecise",
    // Reads the caller's fd_set (a count and that many sockets) and
    // compares: no socket is looked up, no error is set; a set that is
    // not all there goes the usual way.
    "__WSAFDIsSet",
    // A byte swap of the argument: no memory, no state.
    "htonl",
    "htons",
    "ntohl",
    "ntohs",
    // ── #2860: arithmetic on the three arguments, no memory, no state,
    // no last error. A Delphi program scales every measure of every
    // control with it: HeidiSQL 12.23 makes a million such calls before
    // its session manager is up, each one a turn at the process's lock
    // and a walk past every part of the subsystem. ──
    "MulDiv",
];

/// How many arguments a call takes, for those taking more than the four in
/// registers (x64: the rest on the stack above the home space).
pub fn arg_count(name: &str) -> usize {
    match name {
        "MultiByteToWideChar" => 6,
        _ => 4,
    }
}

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
        || ["kernel32.dll", "kernelbase.dll", "winmm.dll", "bcryptprimitives.dll", "ntdll.dll", "msvcrt.dll", "ucrtbase.dll", "ws2_32.dll", "wsock32.dll"].contains(&dll.as_str())
}

pub mod pure;
pub(crate) use pure::mul_div;
pub mod shared;

/// Whether `dll!name` is answered without the lock (for a 64-bit program).
pub fn handles(dll: &str, name: &str) -> bool {
    CALLS.contains(&name) && system_dll(dll) && !ntdll_errno(dll, name)
}

/// NTDLL's `errno` is its own (`ucrt::ntdll_errno`), not the C runtimes',
/// which the heap keeps (#2489).
fn ntdll_errno(dll: &str, name: &str) -> bool {
    name == "_errno" && dll.eq_ignore_ascii_case("ntdll.dll")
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
        // The count stored before the waiter's look at its address (a
        // plain load the store may otherwise pass on a machine where an
        // atomic add is no full barrier: ARM64), as the waker's fence.
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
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
    // (Keyed as the subsystem keys waits: the whole address, #1982.)
    (!waiters.any(*args.first()?)).then_some(0)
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
///
/// With `teb`, the TEB of the calling thread of a 64-bit x86 program:
/// its small blocks are the pool's, which the program's own code takes
/// from the thread's lists and frees onto them (`heap_pool`, #3028).
/// What reaches this is an empty list to fill, a full one to give half
/// back of, or a block that is not the pool's; what the pool cannot do
/// with the memory that is there (its first block, a new table) goes the
/// usual way.
pub fn heap_call_of(name: &str, args: &[u64], heap: &crate::win32::GuestHeap, thread: u32, teb: Option<u32>, memory: &mut dyn Memory) -> Option<u64> {
    use crate::win32::{crt_pool::Present, PoolState, Pooled};
    let small = |i: usize| args.get(i).copied().and_then(|v| u32::try_from(v).ok());
    let Some(teb) = teb.filter(|_| crate::win32::crt_pool::enabled()) else { return heap_call(name, args, heap, thread, memory) };
    match name {
        "malloc" => match heap.pool_alloc(&mut Present(memory), thread, teb, small(0)?) {
            Pooled::Block(block) => return Some(u64::from(block)),
            Pooled::Refused => return None,
            Pooled::Unavailable => {}
        },
        "free" if small(0)? != 0 => match heap.pool_free(&mut Present(memory), thread, small(0)?) {
            PoolState::InUse(_) => return Some(0),
            PoolState::NotInUse | PoolState::Refused => return None,
            PoolState::NotPooled => {}
        },
        "realloc" if small(0)? != 0 => {
            if matches!(heap.pool_settle(&mut Present(memory), small(0)?), PoolState::NotInUse | PoolState::Refused) {
                return None;
            }
        }
        _ => {}
    }
    heap_call(name, args, heap, thread, memory)
}

/// `heap_call_of` by the heap's own books alone (a process without the
/// pool, a block that is not the pool's).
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
            // (In place while it fits in what the block takes, #656.)
            if heap.resize_in_place(old, size) {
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
        // character is written as it would be with the lock. Only by the
        // thread that has the stream's own lock, as MinGW's vfprintf
        // does: any other waits for that the usual way.
        "fputc" => {
            let file = small(1)?;
            if file == 0 || heap.log_stream() != (file, thread) {
                return None;
            }
            let c = arg(0)? as u8;
            // A whole line at a time (#366: `crt_base::to_stderr`).
            crate::win32::crt_base::to_stderr(&[c])?;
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
    // (WinSock's imports by ordinal, as Firefox's are.)
    let name = pure::winsock_ordinal(dll, name).unwrap_or(name);
    match CALLS.iter().position(|&call| call == name) {
        Some(index) if system_dll(dll) && !ntdll_errno(dll, name) => index as u8 + 1,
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

/// The longest string a call without the lock reads (longer ones go the
/// usual way).
const STRING_MAX: usize = 1 << 20;

/// A string of `unit`-byte characters at `at`, without its terminator,
/// read where it is there already (a page at a time: it may end just
/// before a page that is not there). None: not all there, or longer than
/// `max` bytes.
fn read_string_present(memory: &mut dyn Memory, at: u64, unit: usize, max: usize) -> Option<Vec<u8>> {
    let mut text = Vec::new();
    let mut at = at;
    loop {
        let chunk = memory.read_present(at, (0x1000 - (at & 0xFFF)) as usize)?;
        // (A character across a page's end: the usual way.)
        if chunk.len() % unit != 0 {
            return None;
        }
        match chunk.chunks_exact(unit).position(|c| c.iter().all(|&b| b == 0)) {
            Some(end) => {
                text.extend_from_slice(&chunk[..end * unit]);
                return (text.len() <= max).then_some(text);
            }
            None => {
                text.extend_from_slice(&chunk);
                if text.len() > max {
                    return None;
                }
                at += chunk.len() as u64;
            }
        }
    }
}

/// `MultiByteToWideChar(code page, flags, source, bytes, destination,
/// units)` of UTF-8 (VLC converts every path and name it hands Windows:
/// ~4,300 calls in 5 seconds of video, each ~6 us of vlc.exe's lock, #256),
/// reading and writing the program's memory where it is there already.
/// Only what succeeds is answered here, the same way as with the lock
/// (`unicode::utf8_to_wide`); every failure sets the thread's last error,
/// and goes the usual way, as do another code page (the ANSI one is the
/// process's), a flag UTF-8 does not take, no string or a length of 0, an
/// invalid sequence with MB_ERR_INVALID_CHARS, a buffer too small or none,
/// a negative buffer size, and memory not there yet.
fn multi_byte_to_wide_char(args: &[u64], memory: &mut dyn Memory) -> Option<u64> {
    use crate::win32::unicode::{CP_UTF8, MB_ERR_INVALID_CHARS};
    let arg = |i: usize| args.get(i).copied();
    let (code_page, flags, source) = (arg(0)? as u32, arg(1)? as u32, arg(2)?);
    let (length, destination, capacity) = (arg(3)? as u32 as i32, arg(4)?, arg(5)? as u32 as i32);
    if code_page != CP_UTF8 || flags & !MB_ERR_INVALID_CHARS != 0 || source == 0 || length == 0 || capacity < 0 {
        return None;
    }
    if capacity > 0 && (destination == 0 || destination == source) {
        return None;
    }
    // -1 (any negative length, as with the lock): through the terminator.
    let bytes = if length < 0 {
        let mut text = read_string_present(memory, source, 1, STRING_MAX)?;
        text.push(0);
        text
    } else {
        if length as usize > STRING_MAX {
            return None;
        }
        memory.read_present(source, length as usize)?
    };
    let (units, valid) = crate::win32::unicode::utf8_to_wide(&bytes);
    if !valid && flags & MB_ERR_INVALID_CHARS != 0 {
        return None;
    }
    if capacity == 0 {
        return Some(units.len() as u64);
    }
    if (capacity as usize) < units.len() {
        return None;
    }
    let wide: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    memory.write_present(destination, &wide)?;
    Some(units.len() as u64)
}

/// How many vectored exception handlers the process has: what
/// `OutputDebugString` without the lock looks at (`debug_string`). The
/// subsystem keeps it with its list (`nt`, `AddVectoredExceptionHandler`).
#[derive(Debug, Default)]
pub struct VectoredHandlers(std::sync::atomic::AtomicU32);

impl VectoredHandlers {
    /// The process has `count` of them now.
    pub fn set(&self, count: usize) {
        self.0.store(count as u32, std::sync::atomic::Ordering::Release);
    }

    pub fn any(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire) != 0
    }
}

/// `OutputDebugStringA`/`W(text)` without the lock: with no debugger (OTW
/// has none) and no vectored exception handler, the string goes nowhere,
/// unless OTW prints debug strings (OTW_DEBUG_STRINGS): then to the log,
/// as the call with the lock prints it (`[debug] ` and the ANSI text; a W
/// string in the ANSI code page). VLC: ~2,000 calls in 5 s, each ~12 us of
/// vlc.exe's lock (#256). A process with a vectored handler goes the
/// usual way: its handlers see the call's DBG_PRINTEXCEPTION_C (#263);
/// so does every call once a debug monitor may listen (#285).
pub fn debug_string(name: &str, args: &[u64], handlers: &VectoredHandlers, memory: &mut dyn Memory) -> Option<u64> {
    // (A debug monitor that may listen is handed the string with the
    // lock, #285.)
    if !matches!(name, "OutputDebugStringA" | "OutputDebugStringW") || handlers.any() || crate::win32::kobj::debug_monitor_maybe() {
        return None;
    }
    if std::env::var_os("OTW_DEBUG_STRINGS").is_none() {
        return Some(0);
    }
    let at = *args.first()?;
    // (Below 64 KiB the W call hands the A one the pointer as it is.)
    if at < 0x1_0000 {
        return None;
    }
    let text = if name == "OutputDebugStringW" {
        let bytes = read_string_present(memory, at, 2, 2 * 32_767)?;
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        crate::win32::unicode::wide_to_ansi(&units)
    } else {
        read_string_present(memory, at, 1, STRING_MAX)?
    };
    eprint!("[debug] {}", String::from_utf8_lossy(&text));
    Some(0)
}

/// Answer `name(args)` (a 64-bit program's call: the value for RAX), or
/// None: the call goes the usual way, with the lock (nothing was done).
pub fn call(name: &str, args: &[u64], memory: &mut dyn Memory) -> Option<u64> {
    let arg = |i: usize| args.get(i).copied();
    match name {
        "timeGetTime" | "GetTickCount" => Some(crate::win32::clock::uptime_ms() & 0xFFFF_FFFF),
        "GetTickCount64" => Some(crate::win32::clock::uptime_ms()),
        "FlushProcessWriteBuffers" => {
            crate::platform::barrier::flush_process_write_buffers();
            Some(0)
        }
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
        "MultiByteToWideChar" => multi_byte_to_wide_char(args, memory),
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
        _ => pure::call(name, true, args, memory),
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
        // writes the next ones without the lock, for the thread that has
        // the stream's own (`_lock_file`): another's waits for that.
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
        assert_eq!(on("fputc", &[u64::from(b'x'), stderr], &kernel), None, "the stream not locked: the usual way");
        ucrt::call(&ctx, &mut memory, "_lock_file", &[stderr]).unwrap();
        ucrt::call(&ctx, &mut memory, "fputc", &[u64::from(b'['), stderr]).unwrap();
        assert_eq!(on("fputc", &[u64::from(b'x'), stderr], &kernel), Some(u64::from(b'x')), "then without the lock");
        let other = heap_call("fputc", &[u64::from(b'x'), stderr], &kernel, 2, &mut Stack(BTreeMap::new(), 0x8000));
        assert_eq!(other, None, "another thread's waits for the stream");
        assert_eq!(on("fputc", &[0x141, stderr], &kernel), Some(0x41), "as an unsigned char");
        assert_eq!(on("fputc", &[u64::from(b'x'), stdout], &kernel), None, "another stream: the usual way");
        ucrt::call(&ctx, &mut memory, "fputc", &[u64::from(b'o'), stdout]).unwrap();
        assert_eq!(on("fputc", &[u64::from(b'x'), stdout], &kernel), None, "stdout prints each write: not noted");
        ucrt::call(&ctx, &mut memory, "_unlock_file", &[stderr]).unwrap();
        assert_eq!(on("fputc", &[u64::from(b'x'), stderr], &kernel), None, "the stream's lock given back");
        // Each change of where stderr goes forgets it.
        let set_std_handle = |m: &mut crate::win32::nt6::testing::Sparse| {
            crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName("SetStdHandle".into()), &[(-12i32) as u32, 0x1234], 0).unwrap()
        };
        let changes: [&dyn Fn(&mut crate::win32::nt6::testing::Sparse); 3] = [
            &|m| {
                let _ = set_std_handle(m);
            },
            &|m| {
                // (A descriptor that is open: one that is none goes to
                // the invalid-parameter handler, #2424.)
                let copy = ucrt::call(&ctx, m, "_dup", &[1]).unwrap().wide.unwrap();
                let _ = ucrt::call(&ctx, m, "_close", &[copy]);
            },
            &|m| {
                let _ = ucrt::call(&ctx, m, "fclose", &[stdout]);
            },
        ];
        for (i, change) in changes.iter().enumerate() {
            kernel.set_log_stream(stderr as u32, 1);
            change(&mut memory);
            assert_eq!(on("fputc", &[u64::from(b'x'), stderr], &kernel), None, "change {i}");
        }
        // stderr is a file now (SetStdHandle above): not noted.
        ucrt::call(&ctx, &mut memory, "_lock_file", &[stderr]);
        ucrt::call(&ctx, &mut memory, "fputc", &[u64::from(b'x'), stderr]);
        assert_eq!(kernel.log_stream(), (0, 0), "a redirected stderr is not the log");
    }

    #[test]
    fn flush_process_write_buffers_goes_without_the_lock_and_is_a_barrier() {
        // CoreCLR calls it each time it stops threads for a collection
        // (#468): the barrier is the kernel's, nothing of the process's
        // state, so it needs no lock (and waits for no thread holding it).
        assert!(handles("KERNEL32.dll", "FlushProcessWriteBuffers") && handles("api-ms-win-core-processthreads-l1-1-0.dll", "FlushProcessWriteBuffers"));
        let mut program = Program { bytes: BTreeMap::new(), absent: 0..0 };
        let before = crate::platform::barrier::count();
        assert_eq!(call("FlushProcessWriteBuffers", &[], &mut program), Some(0));
        assert!(crate::platform::barrier::count() > before);
    }

    #[test]
    fn utf8_to_utf16_goes_without_the_lock_where_it_succeeds() {
        // VLC's ~4,300 MultiByteToWideChar(CP_UTF8) calls in 5 s of video
        // took vlc.exe's lock (#256). Without it: the conversion, in the
        // program's memory where it is there already.
        const CP_UTF8: u64 = 65001;
        assert!(handles("KERNEL32.dll", "MultiByteToWideChar") && handles("api-ms-win-core-string-l1-1-0.dll", "MultiByteToWideChar"));
        assert_eq!(arg_count("MultiByteToWideChar"), 6, "two on the stack");
        let mut program = Program { bytes: BTreeMap::new(), absent: 0..0 };
        program.write_present(0x9000, "C:\\vlc\\ł€😀.mp4\0".as_bytes()).unwrap();
        let expected: Vec<u16> = "C:\\vlc\\ł€😀.mp4\0".encode_utf16().collect();
        let mb = |program: &mut Program, args: [u64; 6]| call("MultiByteToWideChar", &args, program);
        // The size asked for (no buffer), then the conversion.
        assert_eq!(mb(&mut program, [CP_UTF8, 0, 0x9000, u64::from(u32::MAX), 0, 0]), Some(expected.len() as u64));
        assert_eq!(mb(&mut program, [CP_UTF8, 0, 0x9000, u64::from(u32::MAX), 0xA000, 64]), Some(expected.len() as u64));
        let written = program.read_present(0xA000, expected.len() * 2).unwrap();
        assert_eq!(written.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>(), expected, "a surrogate pair for 😀");
        // A length: exactly those bytes, no terminator added.
        assert_eq!(mb(&mut program, [CP_UTF8, 0, 0x9000, 2, 0xB000, 2]), Some(2));
        assert_eq!(program.read_present(0xB000, 6).unwrap(), [b'C', 0, b':', 0, 0, 0]);
        // MB_ERR_INVALID_CHARS with valid text: the same.
        assert_eq!(mb(&mut program, [CP_UTF8, 8, 0x9000, u64::from(u32::MAX), 0, 0]), Some(expected.len() as u64));
        // An invalid sequence: U+FFFD, as with the lock.
        program.write_present(0x9800, b"a\xE2\x82b\0").unwrap();
        assert_eq!(mb(&mut program, [CP_UTF8, 0, 0x9800, u64::from(u32::MAX), 0xC000, 8]), Some(4));
        assert_eq!(program.read_present(0xC000, 8).unwrap(), [b'a', 0, 0xFD, 0xFF, b'b', 0, 0, 0]);
        // Every failure (it sets the last error), and every other code
        // page or flag: the usual way, nothing written.
        program.write_present(0xD000, &[0xEE; 64]).unwrap();
        for (why, args) in [
            ("invalid, MB_ERR_INVALID_CHARS", [CP_UTF8, 8, 0x9800, u64::from(u32::MAX), 0xD000, 8]),
            ("a buffer too small", [CP_UTF8, 0, 0x9000, u64::from(u32::MAX), 0xD000, 4]),
            ("no buffer for its size", [CP_UTF8, 0, 0x9000, u64::from(u32::MAX), 0, 64]),
            ("a negative size", [CP_UTF8, 0, 0x9000, u64::from(u32::MAX), 0xD000, u64::from(u32::MAX)]),
            ("no string", [CP_UTF8, 0, 0, u64::from(u32::MAX), 0xD000, 64]),
            ("no bytes", [CP_UTF8, 0, 0x9000, 0, 0xD000, 64]),
            ("a flag UTF-8 does not take", [CP_UTF8, 1, 0x9000, u64::from(u32::MAX), 0xD000, 64]),
            ("the ANSI code page", [0, 0, 0x9000, u64::from(u32::MAX), 0xD000, 64]),
            ("code page 1252", [1252, 0, 0x9000, u64::from(u32::MAX), 0xD000, 64]),
            ("the same buffer", [CP_UTF8, 0, 0x9000, u64::from(u32::MAX), 0x9000, 64]),
        ] {
            assert_eq!(mb(&mut program, args), None, "{why}");
            assert_eq!(program.read_present(0xD000, 64).unwrap(), [0xEE; 64], "{why}: nothing written");
        }
        // A string or buffer not there yet: the usual way.
        program.write_present(0xEFFC, b"abcd").unwrap();
        program.absent = 0xF000..0x1_0000;
        assert_eq!(mb(&mut program, [CP_UTF8, 0, 0xEFFC, u64::from(u32::MAX), 0xD000, 64]), None, "its end not there");
        assert_eq!(mb(&mut program, [CP_UTF8, 0, 0xEFFC, 4, 0xD000, 64]), Some(4), "4 bytes, all there");
        assert_eq!(mb(&mut program, [CP_UTF8, 0, 0x9000, u64::from(u32::MAX), 0xF000, 64]), None, "the buffer not there");
    }

    #[test]
    fn utf8_to_utf16_without_the_lock_answers_as_with_it() {
        // For each call, the answer without the lock (when there is one)
        // is the one the subsystem gives with it, the same units written.
        use crate::kernel::pe::ImportName;
        use crate::win32::GuestMemory;
        let texts: [&[u8]; 7] = [b"plain\0", "żółw €\0".as_bytes(), b"\xF0\x9F\x8E\xAC\0", b"\xC0\xAF overlong\0", b"\xED\xA0\x80 surrogate\0", b"cut \xE2\x82\0", b"\xF4\x90\x80\x80 past U+10FFFF\0"];
        for text in texts {
            for flags in [0u32, 8, 1] {
                for (length, capacity) in [(u32::MAX, 0u32), (u32::MAX, 64), (u32::MAX, 3), (text.len() as u32 - 1, 64), (3, 64)] {
                    let ctx = crate::win32::ApiContext::default();
                    let mut locked = crate::win32::nt6::testing::Sparse::new(8);
                    locked.write_bytes(0x9000, text).unwrap();
                    let args = [65001, flags, 0x9000, length, 0xA000, capacity];
                    let with_lock = crate::win32::dispatch_with_memory(&ctx, &mut locked, "KERNEL32.dll", &ImportName::ByName("MultiByteToWideChar".into()), &args, 0).unwrap().value;
                    let mut program = Program { bytes: BTreeMap::new(), absent: 0..0 };
                    program.write_present(0x9000, text).unwrap();
                    let without = call("MultiByteToWideChar", &args.map(u64::from), &mut program);
                    let case = format!("{text:x?} flags {flags} length {length} capacity {capacity}");
                    if let Some(value) = without {
                        assert_eq!(value, u64::from(with_lock), "{case}");
                        let n = value as usize * 2;
                        if capacity != 0 {
                            assert_eq!(program.read_present(0xA000, n).unwrap(), locked.read_bytes(0xA000, n).unwrap(), "{case}");
                        }
                    } else {
                        // Gone the usual way: only for what fails there,
                        // or the flag test of this table (1).
                        assert!(with_lock == 0 || flags == 1, "{case}: answered with the lock, {with_lock}");
                    }
                    // What succeeds with plain flags is answered without it.
                    if with_lock != 0 && flags != 1 {
                        assert!(without.is_some(), "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_debug_string_goes_nowhere_without_the_lock() {
        // OutputDebugString with no debugger and OTW not printing them
        // (OTW_DEBUG_STRINGS unset): nothing to do (VLC: ~2,000 calls in
        // 5 s, each taking vlc.exe's lock, #256). Nothing is read.
        assert!(handles("KERNEL32.dll", "OutputDebugStringW") && handles("KERNEL32.dll", "OutputDebugStringA"));
        assert!(std::env::var_os("OTW_DEBUG_STRINGS").is_none());
        let mut program = Program { bytes: BTreeMap::new(), absent: 0..0x10_0000 };
        let none = VectoredHandlers::default();
        assert_eq!(debug_string("OutputDebugStringW", &[0x9000], &none, &mut program), Some(0));
        assert_eq!(debug_string("OutputDebugStringA", &[0], &none, &mut program), Some(0));
        // A process with a vectored handler: the usual way, where the
        // handler sees the exception (#263); nothing was done.
        let one = VectoredHandlers::default();
        one.set(1);
        assert_eq!(debug_string("OutputDebugStringA", &[0], &one, &mut program), None);
        assert_eq!(debug_string("OutputDebugStringW", &[0x9000], &one, &mut program), None);
        one.set(0);
        assert_eq!(debug_string("OutputDebugStringA", &[0], &one, &mut program), Some(0));
        assert_eq!(call("OutputDebugStringA", &[0], &mut program), None, "not one of call's");
        // With them printed: the string, where it is there already.
        let mut program = Program { bytes: BTreeMap::new(), absent: 0xB000..0xC000 };
        program.write_present(0x9000, &[b'h', 0, b'i', 0, 0xAC, 0x20, b'\n', 0, 0, 0]).unwrap();
        program.write_present(0xAFFE, b"xy").unwrap();
        assert_eq!(read_string_present(&mut program, 0x9000, 2, 100), Some(vec![b'h', 0, b'i', 0, 0xAC, 0x20, b'\n', 0]));
        assert_eq!(read_string_present(&mut program, 0x9000, 2, 4), None, "longer than asked");
        assert_eq!(read_string_present(&mut program, 0xAFFE, 1, 100), None, "running into a page not there");
        program.write_present(0x9FFF, b"a").unwrap();
        assert_eq!(read_string_present(&mut program, 0x9FFF, 2, 100), None, "a character across a page's end");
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
        assert!(handles("msvcrt.dll", "_errno") && !handles("ntdll.dll", "_errno") && super::code("ntdll.dll!_errno") == NOT_HANDLED, "NTDLL's is another variable (#2489)");
        let heap = crate::win32::GuestHeap::default();
        // The subsystem's view of the process's heap (under its lock) and
        // the kernel's (without it) are the same heap.
        let kernel = heap.same();
        let block = on("malloc", &[100], &kernel).expect("a block");
        assert_eq!(heap.size_of(block as u32), Some(100), "the size asked for, seen by the subsystem");
        assert_eq!(heap.extent_of(block as u32), Some(112), "taking 16-byte units of the heap");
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
        assert_eq!(heap.size_of(block as u32), Some(20));
        // Smaller, or as big as what the block takes: the same block, of
        // the new size (#656).
        assert_eq!(realloc(&mut program, block, 8), Some(block));
        assert_eq!(heap.size_of(block as u32), Some(8));
        assert_eq!(realloc(&mut program, block, 32), Some(block));
        assert_eq!(heap.size_of(block as u32), Some(32));
        // Bigger: a new block with the old one's bytes, the old one freed.
        let bytes: Vec<u8> = (1..=32).collect();
        program.write_present(block, &bytes).unwrap();
        let bigger = realloc(&mut program, block, 100).expect("a bigger block");
        assert_ne!(bigger, block);
        assert_eq!(program.read_present(bigger, 32).unwrap(), bytes, "the contents moved");
        assert_eq!(heap.size_of(block as u32), None, "the old block freed");
        assert_eq!(heap.size_of(bigger as u32), Some(100));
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
        // A waiter is keyed by its whole address, as the subsystem keys
        // waits (#1982): a wake-up of the same address above 4 GiB finds it.
        waiters.enter(0x1984_000d_4018);
        assert_eq!(wake_by_address("WakeByAddressSingle", &[0x1984_000d_4018], &waiters), None);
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
