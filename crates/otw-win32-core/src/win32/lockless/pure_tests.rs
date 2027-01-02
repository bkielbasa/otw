//! The calls of `pure` (#2372): each answered without the lock gives
//! what the subsystem gives with it, for a 32-bit and a 64-bit program
//! (its pointers above 4 GiB), on clocks the test holds still; and each
//! refuses before it has done anything where the call with the lock
//! fails or does nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{widen, Args, SystemCalls}};
use crate::win32::lockless::{code, handles, name_of, NOT_HANDLED};
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::{clock, ApiContext, GuestMemory};
use std::collections::BTreeMap;

/// A subsystem's memory as a call without the lock uses it: all of it
/// there (as the hosted runner's `lockless::shared::Program`).
struct Whole<'a>(&'a mut dyn GuestMemory);

impl Memory for Whole<'_> {
    fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes_at(va, len)
    }
    fn write(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes_at(va, bytes)
    }
    fn read_present(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes_at(va, len)
    }
    fn write_present(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes_at(va, bytes)
    }
}

/// The program's memory off the caller's stack, there but for `absent`
/// (as the bare-metal kernel's: only what is mapped already), with what
/// was written counted.
#[derive(Default)]
struct Mapped {
    bytes: BTreeMap<u64, u8>,
    absent: core::ops::Range<u64>,
    writes: usize,
}

impl Mapped {
    fn there(&self, va: u64, len: usize) -> bool {
        va + len as u64 <= self.absent.start || va >= self.absent.end
    }
}

impl Memory for Mapped {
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
        self.writes += 1;
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u64, b);
        }
        Some(())
    }
}

/// 26 December 2026, 10:11:12.345 UTC, a Saturday.
fn a_date() -> Vec<u8> {
    [2026u16, 12, 6, 26, 10, 11, 12, 345].iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// What a call left: RAX (EAX), EDX for a 32-bit program's 64-bit
/// result, and the 0x40 bytes at the place its pointers name.
type Left = (u64, Option<u64>, Vec<u8>);

/// The calls and their arguments, `at` the place their pointers name.
fn cases(at: u64) -> Vec<(&'static str, &'static str, Vec<u64>)> {
    vec![
        ("KERNEL32.dll", "QueryPerformanceCounter", vec![at]),
        ("KERNEL32.dll", "QueryPerformanceFrequency", vec![at + 8]),
        ("ntdll.dll", "RtlQueryPerformanceCounter", vec![at + 0x10]),
        ("ntdll.dll", "NtQueryPerformanceCounter", vec![at, at + 8]),
        ("ntdll.dll", "NtQueryPerformanceCounter", vec![at + 0x18, 0]),
        ("ntdll.dll", "NtQuerySystemTime", vec![at + 0x20]),
        ("KERNEL32.dll", "QueryUnbiasedInterruptTime", vec![at + 0x28]),
        ("api-ms-win-core-realtime-l1-1-1.dll", "QueryUnbiasedInterruptTimePrecise", vec![at + 0x30]),
        // The clocks answered without the lock before (#102), now for a
        // 32-bit program too.
        ("WINMM.dll", "timeGetTime", vec![]),
        ("KERNEL32.dll", "GetTickCount", vec![]),
        ("KERNEL32.dll", "GetTickCount64", vec![]),
        ("KERNEL32.dll", "GetSystemTimeAsFileTime", vec![at + 0x38]),
        ("KERNEL32.dll", "GetSystemTimePreciseAsFileTime", vec![at + 0x30]),
        ("KERNEL32.dll", "GetSystemTime", vec![at + 0x20]),
        ("KERNEL32.dll", "SystemTimeToFileTime", vec![at, at + 0x10]),
        // Arithmetic alone (#2860): a half away from zero, either sign, a
        // divisor of 0, what is above a 64-bit caller's 32 bits unread.
        ("KERNEL32.dll", "MulDiv", vec![96, 120, 96]),
        ("KERNEL32.dll", "MulDiv", vec![7, 1, 2]),
        ("KERNEL32.dll", "MulDiv", vec![0xFFFF_FFF9, 1, 2]),
        ("KERNEL32.dll", "MulDiv", vec![7, 1, 0xFFFF_FFFE]),
        ("KERNEL32.dll", "MulDiv", vec![0xFFFF_FFF9, 0xFFFF_FFFF, 0xFFFF_FFFE]),
        ("KERNEL32.dll", "MulDiv", vec![5, 3, 0]),
        ("KERNEL32.dll", "MulDiv", vec![0x7FFF_FFFF, 0x7FFF_FFFF, 0x7FFF_FFFF]),
        ("KERNEL32.dll", "MulDiv", vec![0x7FFF_FFFF, 2, 1]),
        ("KERNEL32.dll", "MulDiv", vec![0x8000_0000, 1, 2]),
        ("KERNEL32.dll", "MulDiv", vec![1, 1, 0x8000_0000]),
        ("KERNEL32.dll", "MulDiv", vec![1000, 1000, 3]),
    ]
}

/// The clocks held still for this thread, a while after the start.
fn hold_the_clocks() {
    clock::hold_uptime();
    clock::pass(86_400_123);
    clock::stop();
}

#[test]
fn each_call_answers_without_the_lock_as_with_it_for_64_bit_programs_above_4_gib() {
    hold_the_clocks();
    // (The 64-bit MSYS2 runtime's heap: a low half of 0.)
    const AT: u64 = 0x8_0000_0000;
    for (dll, name, args) in cases(AT) {
        assert!(handles(dll, name), "{dll}!{name} is one of the calls");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let (mut locked, mut free) = (High::new(), High::new());
        for m in [&mut locked, &mut free] {
            m.write_bytes_at(AT, &[0xEE; 0x40]).unwrap();
            m.write_bytes_at(AT, &a_date()).unwrap();
        }
        let outcome = SystemCalls::call(&ctx, &mut locked, dll, &ImportName::ByName(name.into()), &Args::new(args.clone(), true), 0).unwrap_or_else(|| panic!("{name}"));
        let with: Left = (outcome.wide.unwrap_or_else(|| widen(outcome.value)), None, locked.read_bytes_at(AT, 0x40).unwrap());
        let answer = answer(name, true, &args, &mut Whole(&mut free)).unwrap_or_else(|| panic!("{name}{args:x?} was not answered"));
        let without: Left = (answer.value, None, free.read_bytes_at(AT, 0x40).unwrap());
        assert_eq!(without, with, "{name}{args:x?}");
        let low: Vec<u32> = (0..0x1_0000u32).filter(|a| free.low.memory.0.contains_key(a)).take(4).collect();
        assert!(low.is_empty(), "{name}: written at the low halves: {low:x?}");
    }
}

#[test]
fn each_call_answers_without_the_lock_as_with_it_for_32_bit_programs() {
    hold_the_clocks();
    const AT: u64 = 0x0012_F000;
    for (dll, name, args) in cases(AT) {
        let ctx = ApiContext::default();
        let (mut locked, mut free) = (Sparse::new(4), Sparse::new(4));
        for m in [&mut locked, &mut free] {
            m.write_bytes_at(AT, &[0xEE; 0x40]).unwrap();
            m.write_bytes_at(AT, &a_date()).unwrap();
        }
        let import = ImportName::ByName(name.into());
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let count = SystemCalls::arg_count(&ctx, dll, &import).unwrap_or_else(|| panic!("{dll}!{name} is missing for 32-bit callers"));
        assert_eq!(args32(name), Some(count), "{name}: the arguments the call pops");
        let outcome = SystemCalls::call(&ctx, &mut locked, dll, &import, &Args::narrow(&narrow), 0).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(outcome.arg_count, count, "{name}");
        let answer = answer(name, false, &args, &mut Whole(&mut free)).unwrap_or_else(|| panic!("{name}{args:x?} was not answered"));
        // (EDX is the callee's to change: it is the result's high half
        // only for a call that returns 64 bits, GetTickCount64. NTDLL's
        // calls with the lock happen to leave 0 there.)
        assert_eq!(answer.wide, name == "GetTickCount64", "{name}");
        let with: Left = (u64::from(outcome.value), outcome.wide.filter(|_| answer.wide).map(|wide| wide >> 32), locked.read_bytes_at(AT, 0x40).unwrap());
        let without: Left = (answer.value & 0xFFFF_FFFF, answer.wide.then_some(answer.value >> 32), free.read_bytes_at(AT, 0x40).unwrap());
        assert_eq!(without, with, "{name}{args:x?}");
    }
}

#[test]
fn the_counter_is_the_clocks_microseconds_and_the_others_what_they_say() {
    // What the comparisons above compare, said once in numbers: on the
    // held clock, 86,400.123 s after the start.
    hold_the_clocks();
    let start = clock::uptime_us();
    let mut memory = Mapped::default();
    assert_eq!(call("QueryPerformanceCounter", true, &[0x1_0000_1000], &mut memory), Some(1));
    let counter = u64::from_le_bytes(memory.read_present(0x1_0000_1000, 8).unwrap().try_into().unwrap());
    assert_eq!(counter, start);
    clock::pass(5);
    assert_eq!(call("NtQueryPerformanceCounter", true, &[0x1_0000_1000, 0x1_0000_1008], &mut memory), Some(0));
    let both = memory.read_present(0x1_0000_1000, 16).unwrap();
    assert_eq!(u64::from_le_bytes(both[..8].try_into().unwrap()), start + 5_000, "5 ms on");
    assert_eq!(u64::from_le_bytes(both[8..].try_into().unwrap()), 1_000_000);
    assert_eq!(call("QueryUnbiasedInterruptTime", false, &[0x2000], &mut memory), Some(1));
    assert_eq!(u64::from_le_bytes(memory.read_present(0x2000, 8).unwrap().try_into().unwrap()), (start + 5_000) / 1000 * 10_000);
    assert_eq!(call("NtQuerySystemTime", true, &[0x3000], &mut memory), Some(0));
    assert_eq!(u64::from_le_bytes(memory.read_present(0x3000, 8).unwrap().try_into().unwrap()), clock::now_filetime());
}

#[test]
fn a_pointer_that_is_null_or_not_there_goes_the_usual_way_with_nothing_written() {
    let mut memory = Mapped { absent: 0x5000..0x6000, ..Mapped::default() };
    for (why, name, args) in [
        ("NULL", "QueryPerformanceCounter", vec![0u64]),
        ("not there", "QueryPerformanceCounter", vec![0x5800]),
        ("across a page that is not there", "QueryPerformanceCounter", vec![0x4FFC]),
        ("NULL", "RtlQueryPerformanceCounter", vec![0]),
        ("NULL", "QueryPerformanceFrequency", vec![0]),
        ("not there", "QueryPerformanceFrequency", vec![0x5000]),
        ("a NULL counter (STATUS_ACCESS_VIOLATION)", "NtQueryPerformanceCounter", vec![0, 0x4000]),
        ("its counter not there", "NtQueryPerformanceCounter", vec![0x5000, 0x4000]),
        ("NULL (STATUS_ACCESS_VIOLATION)", "NtQuerySystemTime", vec![0]),
        ("not there", "NtQuerySystemTime", vec![0x5FF9]),
        ("NULL", "QueryUnbiasedInterruptTime", vec![0]),
        ("not there", "QueryUnbiasedInterruptTimePrecise", vec![0x5100]),
        ("no argument", "QueryPerformanceCounter", vec![]),
        ("one argument", "NtQueryPerformanceCounter", vec![0x4000]),
        ("no argument", "htonl", vec![]),
    ] {
        for x64 in [false, true] {
            assert_eq!(call(name, x64, &args, &mut memory), None, "{name}: {why}");
        }
    }
    assert_eq!(memory.writes, 0, "nothing was written");
    // The frequency's place not there: the counter is written, and the
    // call made again with the lock writes it again.
    assert_eq!(call("NtQueryPerformanceCounter", true, &[0x4000, 0x5000], &mut memory), None);
    assert_eq!(memory.writes, 1);
    // Not this module's calls.
    assert_eq!(call("timeGetTime", true, &[], &mut memory), None);
    assert_eq!(call("PeekMessageW", true, &[0, 0, 0, 0], &mut memory), None);
    assert!(own("__WSAFDIsSet") && !own("timeGetTime") && !own("WakeByAddressSingle"));
}

/// An fd_set of `sockets` at `at` in `memory`: 32-bit, a count and
/// 4-byte SOCKETs; 64-bit, the count, padding and 8-byte SOCKETs.
fn fd_set(memory: &mut Mapped, at: u64, x64: bool, sockets: &[u64]) {
    let size = if x64 { 8 } else { 4 };
    memory.write_present(at, &(sockets.len() as u32).to_le_bytes()).unwrap();
    for (index, socket) in sockets.iter().enumerate() {
        memory.write_present(at + (size + index * size) as u64, &socket.to_le_bytes()[..size]).unwrap();
    }
    memory.writes = 0;
}

#[test]
fn a_socket_is_looked_for_in_the_callers_fd_set_and_nowhere_else() {
    for x64 in [false, true] {
        // (A 64-bit program's set above 4 GiB.)
        let at = if x64 { 0x1984_000d_4000 } else { 0x0012_F000 };
        let mut memory = Mapped::default();
        fd_set(&mut memory, at, x64, &[0x1F4, 0x2C8, 0x33C]);
        let is_set = |memory: &mut Mapped, socket: u64, set: u64| call("__WSAFDIsSet", x64, &[socket, set], memory);
        for socket in [0x1F4, 0x2C8, 0x33C] {
            assert_eq!(is_set(&mut memory, socket, at), Some(1), "x64 {x64}: {socket:#x}");
        }
        assert_eq!(is_set(&mut memory, 0x200, at), Some(0), "x64 {x64}");
        // (The count is not a socket; what follows the last one is not.)
        assert_eq!(is_set(&mut memory, 3, at), Some(0), "x64 {x64}");
        memory.write_present(at + if x64 { 32 } else { 16 }, &0x444u64.to_le_bytes()).unwrap();
        assert_eq!(is_set(&mut memory, 0x444, at), Some(0), "x64 {x64}: past the count");
        // No set, an empty one, a count past FD_SETSIZE: not in it.
        assert_eq!(is_set(&mut memory, 0x1F4, 0), Some(0), "x64 {x64}");
        fd_set(&mut memory, at + 0x1000, x64, &[]);
        assert_eq!(is_set(&mut memory, 0, at + 0x1000), Some(0), "x64 {x64}");
        memory.write_present(at + 0x2000, &65u32.to_le_bytes()).unwrap();
        assert_eq!(is_set(&mut memory, 0, at + 0x2000), Some(0), "x64 {x64}: 65 sockets");
        // A set whose count or sockets are not all there: the usual way.
        memory.absent = at + 0x3000..at + 0x4000;
        assert_eq!(is_set(&mut memory, 0x1F4, at + 0x3000), None, "x64 {x64}");
        fd_set(&mut memory, at + 0x2FF0, x64, &[]);
        memory.write_present(at + 0x2FF0, &4u32.to_le_bytes()).unwrap();
        assert_eq!(is_set(&mut memory, 0x1F4, at + 0x2FF0), None, "x64 {x64}: its sockets run into a page not there");
        // (The last of the test's own writes: the call writes nothing.)
        assert_eq!(memory.writes, 1, "x64 {x64}");
    }
    // A 64-bit set read as a 32-bit one would find the padding and the
    // high halves: each program's own layout.
    let mut memory = Mapped::default();
    fd_set(&mut memory, 0x4000, true, &[0x1F4]);
    assert_eq!(call("__WSAFDIsSet", true, &[0, 0x4000], &mut memory), Some(0));
    assert_eq!(call("__WSAFDIsSet", false, &[0, 0x4000], &mut memory), Some(1), "the padding, to a 32-bit reader");
}

#[test]
fn the_byte_swaps_need_no_memory() {
    let mut memory = Mapped { absent: 0..u64::MAX, ..Mapped::default() };
    for x64 in [false, true] {
        assert_eq!(call("htonl", x64, &[0x0102_0304], &mut memory), Some(0x0403_0201));
        assert_eq!(call("ntohl", x64, &[0x0403_0201], &mut memory), Some(0x0102_0304));
        assert_eq!(call("htons", x64, &[0x0102], &mut memory), Some(0x0201));
        assert_eq!(call("ntohs", x64, &[0xFFFF_0201], &mut memory), Some(0x0102), "the low 16 bits");
        // (What is above the 32 bits of a 64-bit caller's register is not
        // the argument.)
        assert_eq!(call("htonl", x64, &[0xAAAA_BBBB_0000_0001], &mut memory), Some(0x0100_0000));
    }
    // A result from 0xFFFF0000 up in a 64-bit program's RAX: as every
    // call with the lock leaves it there (`syscall::widen`).
    assert_eq!(call("htonl", true, &[0x0000_FFFF], &mut memory), Some(widen(0xFFFF_0000)));
    assert_eq!(call("htonl", false, &[0x0000_FFFF], &mut memory), Some(0xFFFF_0000));
}

#[test]
fn mul_div_needs_no_memory_and_rounds_a_half_away_from_zero() {
    // (Nothing of the program's memory is there: it is not asked for.)
    let mut memory = Mapped { absent: 0..u64::MAX, ..Mapped::default() };
    let minus = |value: i32| u64::from(value as u32);
    for x64 in [false, true] {
        let left = |value: i32| if x64 { widen(value as u32) } else { u64::from(value as u32) };
        assert_eq!(call("MulDiv", x64, &[96, 120, 96], &mut memory), Some(120));
        assert_eq!(call("MulDiv", x64, &[7, 1, 2], &mut memory), Some(4), "3.5 is 4");
        assert_eq!(call("MulDiv", x64, &[minus(-7), 1, 2], &mut memory), Some(left(-4)), "-3.5 is -4");
        assert_eq!(call("MulDiv", x64, &[7, 1, minus(-2)], &mut memory), Some(left(-4)));
        assert_eq!(call("MulDiv", x64, &[minus(-7), 1, minus(-2)], &mut memory), Some(4));
        assert_eq!(call("MulDiv", x64, &[1000, 1000, 3], &mut memory), Some(333_333));
        assert_eq!(call("MulDiv", x64, &[5, 3, 0], &mut memory), Some(left(-1)), "a divisor of 0");
        assert_eq!(call("MulDiv", x64, &[0x7FFF_FFFF, 2, 1], &mut memory), Some(left(-1)), "overflow");
        assert_eq!(call("MulDiv", x64, &[minus(-32768), 65536, 1], &mut memory), Some(left(-1)), "-0x80000000 overflows");
        // The product whole, not its low 32 bits.
        assert_eq!(call("MulDiv", x64, &[0x7FFF_FFFF, 0x7FFF_FFFF, 0x7FFF_FFFF], &mut memory), Some(0x7FFF_FFFF));
        // (What is above the 32 bits of a 64-bit caller's registers is
        // not the arguments.)
        assert_eq!(call("MulDiv", x64, &[0xAAAA_0000_0000_0007, 0xBBBB_0000_0000_0001, 0xCCCC_0000_0000_0002], &mut memory), Some(4));
        // Two arguments only: not answered (the usual way).
        assert_eq!(call("MulDiv", x64, &[7, 1], &mut memory), None);
    }
    assert_eq!(memory.writes, 0);
    assert_eq!(args32("MulDiv"), Some(3));
    assert_eq!(name_of(code("KERNEL32.dll!MulDiv")), Some("MulDiv"));
    assert_eq!(name_of(code("api-ms-win-core-kernel32-legacy-l1-1-0.dll!MulDiv")), Some("MulDiv"));
    assert_eq!(code("rtl280.bpl!MulDiv"), NOT_HANDLED, "a program's own MulDiv");
}

#[test]
fn the_calls_are_known_by_name_and_winsocks_by_ordinal_from_the_systems_dlls_only() {
    for name in OWN {
        let dll = if name.starts_with("Nt") || name.starts_with("Rtl") {
            "ntdll.dll"
        } else if name.starts_with("Query") || *name == "MulDiv" {
            "KERNEL32.dll"
        } else {
            "ws2_32.dll"
        };
        assert_eq!(name_of(code(&format!("{dll}!{name}"))), Some(*name));
        assert_eq!(code(&format!("mozglue.dll!{name}")), NOT_HANDLED, "a program's own {name}");
    }
    assert_eq!(name_of(code("api-ms-win-core-profile-l1-1-0.dll!QueryPerformanceCounter")), Some("QueryPerformanceCounter"));
    assert_eq!(name_of(code("KERNELBASE.dll!QueryPerformanceFrequency")), Some("QueryPerformanceFrequency"));
    // As Firefox imports them (OTW_STATS: "WSOCK32 #151", "WSOCK32 #8").
    for (ordinal, name) in [(8, "htonl"), (9, "htons"), (14, "ntohl"), (15, "ntohs"), (151, "__WSAFDIsSet")] {
        for dll in ["WSOCK32.dll", "ws2_32.dll", "WS2_32.DLL"] {
            assert_eq!(name_of(code(&format!("{dll}!#{ordinal}"))), Some(name), "{dll} #{ordinal}");
        }
        assert_eq!(code(&format!("KERNEL32.dll!#{ordinal}")), NOT_HANDLED, "another DLL's ordinal {ordinal}");
    }
    // The other ordinals of WinSock take the lock (#3: closesocket).
    for ordinal in [1, 3, 16, 18, 115, 152] {
        assert_eq!(code(&format!("WSOCK32.dll!#{ordinal}")), NOT_HANDLED, "#{ordinal}");
    }
    // A 32-bit program's calls: those of the table only.
    for name in ["malloc", "free", "WakeByAddressSingle", "MultiByteToWideChar", "ProcessPrng", "OutputDebugStringW", "FlushProcessWriteBuffers"] {
        assert_eq!(args32(name), None, "{name}");
        assert_eq!(answer(name, false, &[0, 0, 0, 0], &mut Mapped::default()), None, "{name}");
    }
}
