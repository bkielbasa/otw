//! WS2_32's GetAddrInfoExW and GetAddrInfoExA, FreeAddrInfoExW and
//! FreeAddrInfoEx, GetAddrInfoExCancel and GetAddrInfoExOverlappedResult
//! (#1643): the .NET runtime's System.Net.NameResolution looks up
//! GetAddrInfoExCancel by name and, finding it, resolves names with an
//! OVERLAPPED and a completion routine.
//!
//! As measured on Windows (`iphlp1614.c r1642`, run 51329895686, Server
//! 2025 and 2022, x86 and x64):
//!
//! - ADDRINFOEX is 44 bytes in a 32-bit process (flags, family, socktype,
//!   protocol, addrlen, canonname 20, addr 24, blob 28, bloblen 32,
//!   provider 36, next 40) and 72 in a 64-bit one (addrlen a size_t at 16,
//!   canonname 24, addr 32, blob 40, bloblen 48, provider 56, next 64).
//!   An answer has the socket type and protocol of the hints as they are
//!   (SOCK_STREAM with protocol 0), no blob and no provider, ai_flags
//!   AI_NUMERICHOST for an address given as text and 0 otherwise, and a
//!   canonical name only for AI_CANONNAME (an address's own text).
//! - The result pointer is set to NULL first, an OVERLAPPED's Internal to
//!   WSAEINPROGRESS and the handle to NULL. A timeout, a handle or a
//!   routine without an OVERLAPPED is WSAEINVAL, as is an OVERLAPPED with
//!   neither an event nor a routine or with both. A name space other than
//!   NS_ALL and NS_DNS is WSASERVICE_NOT_FOUND; a family there is none of
//!   WSAEAFNOSUPPORT (Server 2022; 2025 answered WSA_NOT_ENOUGH_MEMORY);
//!   no name and no service WSAHOST_NOT_FOUND; no name the loopback
//!   address (0.0.0.0 with AI_PASSIVE); a service that is no number and
//!   no known name port 0. The value is the error, WSAGetLastError's too.
//! - An address given as text is answered in the call even with an
//!   OVERLAPPED (0, its Internal left WSAEINPROGRESS, no event, no
//!   routine, the handle NULL). A name with one is WSA_IO_PENDING, the
//!   handle set; when the lookup ends the result is set, Internal is its
//!   error (0, WSAHOST_NOT_FOUND) and InternalHigh 0, then the event is
//!   set, or the routine called on another thread with (error, 0,
//!   OVERLAPPED), no alertable wait needed.
//! - GetAddrInfoExCancel of a lookup under way answers 0 and ends it with
//!   WSA_E_CANCELLED (its routine called on the cancelling thread, or its
//!   event set; the result left NULL); of NULL, a pointer to NULL, a
//!   handle that is none or a lookup that ended WSA_INVALID_HANDLE, the
//!   last error left alone. GetAddrInfoExOverlappedResult is the
//!   OVERLAPPED's Internal as it is (WSAEINVAL for NULL), the last error
//!   left alone.
//!
//! OTW asks the hosts file, the DNS cache and the name servers in the
//! call (`winsock::lookup_host`, without the process's lock), so its
//! lookups have ended when GetAddrInfoExW returns: their event is set or
//! their routine submitted before it does, and GetAddrInfoExCancel finds
//! none under way. OTW has no IPv6 addresses: names answer IPv4 only
//! (Windows' localhost gives ::1 first), AF_INET6 none
//! (WSAHOST_NOT_FOUND), as getaddrinfo does here. Windows faults for a
//! NULL result pointer; OTW answers WSAEINVAL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{Ipv4Addr, Ipv6Addr};

use crate::kernel::pe::ImportName;
use crate::win32::netcfg::resolver::ServerFailure;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const WSA_INVALID_HANDLE: u32 = 6;
const WSA_IO_PENDING: u32 = 997;
const WSAEINVAL: u32 = 10022;
const WSAEINPROGRESS: u32 = 10036;
const WSAEAFNOSUPPORT: u32 = 10047;
const WSASERVICE_NOT_FOUND: u32 = 10108;
const WSAHOST_NOT_FOUND: u32 = 11001;
const WSATRY_AGAIN: u32 = 11002;

const AF_UNSPEC: u32 = 0;
const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;
const NS_ALL: u32 = 0;
const NS_DNS: u32 = 12;
const AI_PASSIVE: u32 = 1;
const AI_CANONNAME: u32 = 2;
const AI_NUMERICHOST: u32 = 4;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetAddrInfoExW" | "GetAddrInfoExA" => 10,
        "FreeAddrInfoExW" | "FreeAddrInfoEx" | "GetAddrInfoExCancel" | "GetAddrInfoExOverlappedResult" => 1,
        _ => return None,
    })
}

/// ADDRINFOEX's size and the places of its pointers in a process of
/// `ptr_size`: (size, canonname, addr, next).
pub fn layout(ptr_size: u32) -> (u32, u32, u32, u32) {
    if ptr_size == 8 { (72, 24, 32, 64) } else { (44, 20, 24, 40) }
}

/// What a lookup asks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub name: Option<String>,
    pub service: Option<String>,
    pub namespace: u32,
    pub flags: u32,
    pub family: u32,
    pub socktype: u32,
    pub protocol: u32,
}

/// An address of an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Address {
    V4(Ipv4Addr),
    V6(Ipv6Addr),
}

/// A lookup's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub addresses: Vec<Address>,
    pub port: u16,
    /// The name was an address (AI_NUMERICHOST in the answer; answered in
    /// the call even with an OVERLAPPED).
    pub numeric: bool,
    pub canonical: Option<String>,
}

/// A service as a port: a number, a known name, else 0.
fn port_of(service: Option<&str>) -> u16 {
    let Some(service) = service else { return 0 };
    service.parse().ok().or_else(|| crate::win32::winsock::service_port(service.as_bytes(), b"").map(|(port, _)| port)).unwrap_or(0)
}

/// The answer to `query` or its WinSock error; `resolve` gives a name's
/// addresses.
pub fn answer(query: &Query, resolve: &dyn Fn(&str) -> Result<Vec<Ipv4Addr>, ServerFailure>) -> Result<Answer, u32> {
    if query.namespace != NS_ALL && query.namespace != NS_DNS {
        return Err(WSASERVICE_NOT_FOUND);
    }
    if !matches!(query.family, AF_UNSPEC | AF_INET | AF_INET6) {
        return Err(WSAEAFNOSUPPORT);
    }
    let port = port_of(query.service.as_deref());
    let canonical = |name: &str| (query.flags & AI_CANONNAME != 0).then(|| name.to_string());
    let v4 = query.family != AF_INET6;
    let Some(name) = query.name.as_deref() else {
        if query.service.is_none() || !v4 {
            return Err(WSAHOST_NOT_FOUND);
        }
        let address = if query.flags & AI_PASSIVE != 0 { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
        return Ok(Answer { addresses: vec![Address::V4(address)], port, numeric: false, canonical: None });
    };
    if let Ok(address) = name.parse::<Ipv4Addr>() {
        if !v4 {
            return Err(WSAHOST_NOT_FOUND);
        }
        return Ok(Answer { addresses: vec![Address::V4(address)], port, numeric: true, canonical: canonical(name) });
    }
    if let Ok(address) = name.parse::<Ipv6Addr>() {
        if query.family == AF_INET {
            return Err(WSAHOST_NOT_FOUND);
        }
        return Ok(Answer { addresses: vec![Address::V6(address)], port, numeric: true, canonical: canonical(name) });
    }
    if !v4 {
        return Err(WSAHOST_NOT_FOUND);
    }
    match resolve(name) {
        Err(ServerFailure) => Err(WSATRY_AGAIN),
        Ok(addresses) if addresses.is_empty() => Err(WSAHOST_NOT_FOUND),
        Ok(addresses) => Ok(Answer { addresses: addresses.into_iter().map(Address::V4).collect(), port, numeric: false, canonical: canonical(name) }),
    }
}

/// The ADDRINFOEX chain of `answer` (0 if no memory), each with its
/// sockaddr in the same block, the canonical name in the first's.
pub fn build(ctx: &ApiContext, memory: &mut dyn GuestMemory, query: &Query, answer: &Answer, wide: bool) -> u32 {
    let ptr = memory.ptr_size();
    let (size, canonname_at, addr_at, next_at) = layout(ptr);
    let mut next = 0u32;
    for (index, address) in answer.addresses.iter().enumerate().rev() {
        let name: Vec<u8> = match (&answer.canonical, index) {
            (Some(text), 0) if wide => text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect(),
            (Some(text), 0) => text.bytes().chain([0]).collect(),
            _ => Vec::new(),
        };
        let Some(block) = ctx.shared.borrow_mut().heap.alloc(size + 28 + name.len() as u32) else { break };
        let mut info = vec![0u8; (size + 28) as usize];
        let flags = if answer.numeric { AI_NUMERICHOST } else { 0 };
        let (family, length): (u16, u32) = match address {
            Address::V4(_) => (AF_INET as u16, 16),
            Address::V6(_) => (AF_INET6 as u16, 28),
        };
        for (at, value) in [(0, flags), (4, u32::from(family)), (8, query.socktype), (12, query.protocol), (16, length)] {
            info[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        let put_ptr = |info: &mut Vec<u8>, at: u32, value: u32| info[at as usize..at as usize + 4].copy_from_slice(&value.to_le_bytes());
        if !name.is_empty() {
            put_ptr(&mut info, canonname_at, block + size + 28);
        }
        put_ptr(&mut info, addr_at, block + size);
        put_ptr(&mut info, next_at, next);
        let s = size as usize;
        info[s..s + 2].copy_from_slice(&family.to_le_bytes());
        info[s + 2..s + 4].copy_from_slice(&answer.port.to_be_bytes());
        match address {
            Address::V4(a) => info[s + 4..s + 8].copy_from_slice(&a.octets()),
            Address::V6(a) => info[s + 8..s + 24].copy_from_slice(&a.octets()),
        }
        info.extend(name);
        let _ = memory.write_bytes(block, &info);
        next = block;
    }
    next
}

/// FreeAddrInfoEx(W)(chain).
fn free(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut info: u32) {
    let (_, _, _, next_at) = layout(memory.ptr_size());
    for _ in 0..256 {
        if info == 0 {
            break;
        }
        let next = memory.read_ptr(info + next_at).unwrap_or(0) as u32;
        ctx.shared.borrow_mut().heap.free(info);
        info = next;
    }
}

/// How a lookup with an OVERLAPPED tells it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    /// Its routine, on another thread: (error, bytes, OVERLAPPED).
    Routine { routine: u64, args: [u64; 3] },
    /// Its event set.
    Event(u32),
}

/// The process's lookups: the next handle.
#[derive(Default)]
struct Lookups {
    next: u32,
}

/// The text at `va`, whole (a 64-bit program's may be above 4 GiB, #2024).
fn read_text(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<String> {
    if va == 0 {
        return None;
    }
    Some(if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))
    } else {
        let bytes = memory.read_bytes_at(va, 256).unwrap_or_default();
        String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len())]).into_owned()
    })
}

/// GetAddrInfoEx(W)(name, service, name space, provider, hints, &result,
/// timeout, overlapped, routine, &handle): the error; `resolve` gives a
/// name's addresses, and the completion of one with an OVERLAPPED is
/// handed to `complete`.
pub fn get_addr_info_ex(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    wide: bool,
    resolve: &dyn Fn(&str) -> Result<Vec<Ipv4Addr>, ServerFailure>,
    complete: &mut dyn FnMut(&ApiContext, &mut dyn GuestMemory, Completion),
) -> u32 {
    // (Every pointer whole: a 64-bit program's may be above 4 GiB, #2024.)
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let (name_at, service_at, hints_at) = (whole(0), whole(1), whole(4));
    let (result_out, timeout, overlapped, routine, handle_out) = (whole(5), args[6], whole(7), whole(8), whole(9));
    let ptr = u64::from(memory.ptr_size());
    if result_out != 0 {
        let _ = memory.write_ptr_at(result_out, 0);
    }
    if overlapped != 0 {
        let _ = memory.write_ptr_at(overlapped, u64::from(WSAEINPROGRESS));
    }
    if handle_out != 0 {
        let _ = memory.write_ptr_at(handle_out, 0);
    }
    let event = if overlapped == 0 { 0 } else { memory.read_ptr_at(overlapped + 2 * ptr + 8).unwrap_or(0) as u32 };
    let refused = result_out == 0
        || (overlapped == 0 && (timeout != 0 || handle_out != 0 || routine != 0))
        || (overlapped != 0 && (event == 0) == (routine == 0));
    if refused {
        return WSAEINVAL;
    }
    let mut hints = |i: u64| if hints_at == 0 { 0 } else { memory.read_u32_at(hints_at + 4 * i).unwrap_or(0) };
    let (flags, family, socktype, protocol) = (hints(0), hints(1), hints(2), hints(3));
    let query = Query { name: read_text(memory, name_at, wide), service: read_text(memory, service_at, wide), namespace: args[2], flags, family, socktype, protocol };
    let answered = answer(&query, resolve);
    let numeric = query.name.as_deref().is_none_or(|name| name.parse::<Ipv4Addr>().is_ok() || name.parse::<Ipv6Addr>().is_ok());
    if overlapped == 0 || numeric || matches!(answered, Err(WSASERVICE_NOT_FOUND | WSAEAFNOSUPPORT)) {
        return match answered {
            Ok(found) => {
                let first = build(ctx, memory, &query, &found, wide);
                let _ = memory.write_ptr_at(result_out, u64::from(first));
                0
            }
            Err(code) => code,
        };
    }
    // A name with an OVERLAPPED: ended here, told as Windows tells it.
    let status = match answered {
        Ok(found) => {
            let first = build(ctx, memory, &query, &found, wide);
            let _ = memory.write_ptr_at(result_out, u64::from(first));
            0
        }
        Err(code) => code,
    };
    let _ = memory.write_ptr_at(overlapped, u64::from(status));
    let _ = memory.write_ptr_at(overlapped + ptr, 0);
    if handle_out != 0 {
        let handle = {
            let mut shared = ctx.shared.borrow_mut();
            let lookups = shared.ext.get_mut::<Lookups>();
            lookups.next = lookups.next.wrapping_add(1).max(1);
            0x4C00_0000 | (lookups.next & 0x00FF_FFFF)
        };
        let _ = memory.write_ptr_at(handle_out, u64::from(handle));
    }
    let completion = if routine != 0 {
        Completion::Routine { routine, args: [u64::from(status), 0, overlapped] }
    } else {
        Completion::Event(event)
    };
    complete(ctx, memory, completion);
    WSA_IO_PENDING
}

fn kernel32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// A lookup's end told: its event set, or its routine called on a thread
/// of its own.
pub fn complete(ctx: &ApiContext, memory: &mut dyn GuestMemory, completion: Completion) {
    match completion {
        Completion::Routine { routine, args } => {
            let _ = crate::win32::workers::submit_call(ctx, memory, routine, &args);
        }
        Completion::Event(event) => {
            kernel32(ctx, memory, "SetEvent", &[event]);
        }
    }
}

pub(crate) fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], looked: Option<&crate::win32::winsock::Looked>) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let set_error = |code: u32| crate::win32::winsock::set_last_error(ctx, code);
    let value = match name {
        "GetAddrInfoExW" | "GetAddrInfoExA" => {
            let resolve = |host: &str| crate::win32::winsock::lookup_handed(looked, host);
            let code = get_addr_info_ex(ctx, memory, args, name.ends_with('W'), &resolve, &mut complete);
            set_error(code);
            code
        }
        // (list): a list OTW built, below 4 GiB. A 64-bit program's
        // pointer above is none of OTW's: nothing is freed, where its low
        // half could name another block (#2028).
        "FreeAddrInfoExW" | "FreeAddrInfoEx" => {
            let list = crate::win32::x64::whole_arg(ctx, args, 0);
            if let Ok(list) = u32::try_from(list) {
                free(ctx, memory, list);
            }
            0
        }
        // (&handle): no lookup of OTW's is under way once GetAddrInfoExW
        // has returned.
        "GetAddrInfoExCancel" => WSA_INVALID_HANDLE,
        // (overlapped): its Internal as it is.
        "GetAddrInfoExOverlappedResult" => {
            let overlapped = crate::win32::x64::whole_arg(ctx, args, 0);
            if overlapped == 0 {
                WSAEINVAL
            } else {
                memory.read_ptr_at(overlapped).unwrap_or(0) as u32
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
#[path = "addrinfo_ex_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "addrinfo_ex_high_tests.rs"]
mod high_tests;
