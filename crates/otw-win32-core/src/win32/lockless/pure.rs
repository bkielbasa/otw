//! The calls answered without the lock that read only the machine's
//! clock or the caller's memory, for 32-bit and 64-bit programs (#2372).
//!
//! Idle Firefox made 220,000 `QueryPerformanceCounter` calls a minute,
//! 117,000 `__WSAFDIsSet`, 29,000 `htonl`, each one a turn at its main
//! process's lock, which half of all takes found held. None of them
//! needs the process: why each is safe is said at its entry in
//! `lockless::CALLS`. Each gives what the call with the lock gives
//! (`pure_tests`, and `winsock::lockless_tests` for WinSock's), or
//! refuses (None) before it has done anything the call with the lock
//! does not do over: a pointer that is NULL or not there, where that
//! call fails or does nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::Memory;
use crate::kernel::lockless::Answer;

/// The performance counter's ticks a second (`QueryPerformanceFrequency`).
const FREQUENCY: u64 = 1_000_000;

/// The most sockets an fd_set holds (a longer one is no set: not in it).
const FD_SETSIZE: usize = 64;

/// The calls [`call`] answers.
const OWN: &[&str] = &[
    "QueryPerformanceCounter",
    "RtlQueryPerformanceCounter",
    "QueryPerformanceFrequency",
    "NtQueryPerformanceCounter",
    "NtQuerySystemTime",
    "QueryUnbiasedInterruptTime",
    "QueryUnbiasedInterruptTimePrecise",
    "__WSAFDIsSet",
    "htonl",
    "htons",
    "ntohl",
    "ntohs",
    "MulDiv",
];

/// Whether [`call`] answers `name`.
pub fn own(name: &str) -> bool {
    OWN.contains(&name)
}

/// A WinSock import by ordinal (`#151` of ws2_32.dll or wsock32.dll, as
/// an import is described) as the name it stands for, for those answered
/// without the lock. The two DLLs give them the same ordinals.
pub fn winsock_ordinal(dll: &str, name: &str) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("ws2_32.dll") && !dll.eq_ignore_ascii_case("wsock32.dll") {
        return None;
    }
    Some(match name {
        "#8" => "htonl",
        "#9" => "htons",
        "#14" => "ntohl",
        "#15" => "ntohs",
        "#151" => "__WSAFDIsSet",
        _ => return None,
    })
}

/// How many arguments a 32-bit program's call takes (stdcall: the call
/// pops them), for the calls such a program gets answered without the
/// lock; None: only a 64-bit program's is (the heap's calls are cdecl
/// and keep 32-bit blocks another way, a wake-up is left to the lock).
pub fn args32(name: &str) -> Option<usize> {
    Some(match name {
        "timeGetTime" | "GetTickCount" | "GetTickCount64" => 0,
        "GetSystemTimeAsFileTime" | "GetSystemTimePreciseAsFileTime" | "GetSystemTime" | "QueryPerformanceCounter" | "RtlQueryPerformanceCounter"
        | "QueryPerformanceFrequency" | "NtQuerySystemTime" | "QueryUnbiasedInterruptTime" | "QueryUnbiasedInterruptTimePrecise" | "htonl" | "htons" | "ntohl"
        | "ntohs" => 1,
        "SystemTimeToFileTime" | "NtQueryPerformanceCounter" | "__WSAFDIsSet" => 2,
        "MulDiv" => 3,
        _ => return None,
    })
}

/// Write `bytes` at `va`: on the caller's stack, or anywhere it is there
/// and writable already. None for NULL and for a place that is not.
fn put(memory: &mut dyn Memory, va: u64, bytes: &[u8]) -> Option<()> {
    if va == 0 {
        return None;
    }
    match memory.write(va, bytes) {
        Some(()) => Some(()),
        None => memory.write_present(va, bytes),
    }
}

/// Read `len` bytes at `va`, likewise.
fn get(memory: &mut dyn Memory, va: u64, len: usize) -> Option<Vec<u8>> {
    match memory.read(va, len) {
        Some(bytes) => Some(bytes),
        None => memory.read_present(va, len),
    }
}

/// `__WSAFDIsSet(socket, set)`: whether the fd_set at `set` (a count,
/// then that many SOCKETs, pointer-sized and so aligned) holds `socket`,
/// as `winsock`'s `read_fd_set` reads it: no set, or a count past
/// FD_SETSIZE, holds nothing.
fn fd_is_set(socket: u32, set: u64, x64: bool, memory: &mut dyn Memory) -> Option<u64> {
    if set == 0 {
        return Some(0);
    }
    let count = u32::from_le_bytes(get(memory, set, 4)?.try_into().ok()?) as usize;
    if count == 0 || count > FD_SETSIZE {
        return Some(0);
    }
    let size = if x64 { 8 } else { 4 };
    let sockets = get(memory, set.checked_add(size as u64)?, count * size)?;
    // (A socket is a handle: its low 32 bits, as the subsystem keeps it.)
    Some(u64::from(sockets.chunks_exact(size).any(|entry| entry[..4] == socket.to_le_bytes())))
}

/// `MulDiv(a, b, c)`: `a * b / c` as 32-bit signed numbers, rounded to
/// the nearest with halves away from zero (`muldiv2889.c`, #2889); `-1`
/// for a divisor of `0` or a rounded magnitude past `0x7FFF_FFFF`
/// (`[-0x7FFF_FFFF, +0x7FFF_FFFF]`). Negative arguments are negated in
/// 32-bit signed two's complement: on x64 the product is signed 64-bit
/// cast to `u64` with `(c as u32) >> 1`; on x86 the product is unsigned
/// 32x32->64 with `(c >> 1) as u32`. KERNEL32's own call
/// (`kernel32::dispatch`) is this function too.
pub fn mul_div(a: u32, b: u32, c: u32, x64: bool) -> u32 {
    if c == 0 {
        return u32::MAX;
    }
    let mut sign = false;
    let [mut a, mut b, mut c] = [a as i32, b as i32, c as i32];
    for v in [&mut a, &mut b, &mut c] {
        if *v < 0 {
            *v = v.wrapping_neg();
            sign = !sign;
        }
    }
    let (product, half) = if x64 {
        ((i64::from(a) * i64::from(b)) as u64, u64::from((c as u32) >> 1))
    } else {
        (u64::from(a as u32) * u64::from(b as u32), u64::from((c >> 1) as u32))
    };
    let q = (product + half) / u64::from(c as u32);
    if q > i32::MAX as u64 {
        return u32::MAX;
    }
    (if sign { -(q as i32) } else { q as i32 }) as u32
}

/// A 32-bit result in a 64-bit program's RAX, as the call with the lock
/// leaves it.
fn result(value: u32, x64: bool) -> u64 {
    if x64 { crate::kernel::syscall::widen(value) } else { u64::from(value) }
}

/// Answer `name(args)` of a 64-bit (`x64`) or 32-bit program, for the
/// calls of [`OWN`]: the value for RAX (EAX), or None: the call goes the
/// usual way, with the lock.
pub fn call(name: &str, x64: bool, args: &[u64], memory: &mut dyn Memory) -> Option<u64> {
    use crate::win32::clock;
    let arg = |i: usize| args.get(i).copied();
    match name {
        "QueryPerformanceCounter" | "RtlQueryPerformanceCounter" => {
            put(memory, arg(0)?, &clock::uptime_us().to_le_bytes())?;
            Some(1)
        }
        "QueryPerformanceFrequency" => {
            put(memory, arg(0)?, &FREQUENCY.to_le_bytes())?;
            Some(1)
        }
        // (&counter, &frequency or NULL): STATUS_SUCCESS.
        "NtQueryPerformanceCounter" => {
            let (counter, frequency) = (arg(0)?, arg(1)?);
            put(memory, counter, &clock::uptime_us().to_le_bytes())?;
            if frequency != 0 {
                put(memory, frequency, &FREQUENCY.to_le_bytes())?;
            }
            Some(0)
        }
        "NtQuerySystemTime" => {
            put(memory, arg(0)?, &clock::now_filetime().to_le_bytes())?;
            Some(0)
        }
        "QueryUnbiasedInterruptTime" | "QueryUnbiasedInterruptTimePrecise" => {
            put(memory, arg(0)?, &(clock::uptime_ms() * 10_000).to_le_bytes())?;
            Some(1)
        }
        "__WSAFDIsSet" => fd_is_set(arg(0)? as u32, arg(1)?, x64, memory),
        "htonl" | "ntohl" => Some(result((arg(0)? as u32).swap_bytes(), x64)),
        "htons" | "ntohs" => Some(u64::from((arg(0)? as u16).swap_bytes())),
        "MulDiv" => Some(result(mul_div(arg(0)? as u32, arg(1)? as u32, arg(2)? as u32, x64), x64)),
        _ => None,
    }
}

/// Answer `name(args)` of a 32-bit or 64-bit program for the kernel
/// (`kernel::lockless::Calls`): [`call`]'s calls, and the clocks of
/// `lockless::call`, which read no pointer-sized thing in the program's
/// memory and so are the same for both. A 32-bit program only gets the
/// calls of [`args32`].
pub fn answer(name: &str, x64: bool, args: &[u64], memory: &mut dyn Memory) -> Option<Answer> {
    if !x64 {
        args32(name)?;
    }
    let value = if own(name) { call(name, x64, args, memory)? } else { super::call(name, args, memory)? };
    Some(Answer { value, wide: name == "GetTickCount64" })
}

#[cfg(test)]
#[path = "pure_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "muldiv2889_tests.rs"]
mod muldiv2889_tests;
