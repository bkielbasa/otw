//! WS2_32's WSALookupServiceBeginW/A, WSALookupServiceNextW/A and
//! WSALookupServiceEnd (#2132): the networks the machine is on (NS_NLA,
//! Chromium's network change notifier and its "is the machine online"
//! guess), and a host's name and addresses (NS_DNS).
//!
//! As measured on Windows (windows-oracle `vsc2132.c`, runs 51767167001
//! and round b 51767961324; Server 2025 and 2022, x86 and x64 alike but
//! for the sizes; testdata/vsc2132-windows.txt, vsc2132b-windows.txt):
//!
//! - Before WSAStartup: SOCKET_ERROR, WSANOTINITIALISED. No query set or
//!   no handle out WSAEFAULT; a dwSize under the set's WSAEINVAL (more is
//!   taken); NS_DNS (or NS_ALL) without a service class
//!   ERROR_INVALID_PARAMETER; a namespace there is none of
//!   WSASERVICE_NOT_FOUND.
//! - Next with too small a buffer: WSAEFAULT, the length set to what the
//!   result needs (a success leaves it). Past the last result
//!   WSA_E_NO_MORE, and again. End: 0; a handle ended already (or none)
//!   WSA_INVALID_HANDLE. Next's flags choose what a result holds; 0 is
//!   Begin's.
//! - NS_NLA: a result per network, `dwNameSpace` 15, `dwOutputFlags`
//!   0x10, nothing else but what was asked: LUP_RETURN_NAME the network's
//!   name right after the set, LUP_RETURN_BLOB a BLOB after it (8-byte
//!   aligned) and its data after that: two NLA_BLOB entries of 1048 bytes,
//!   NLA_CONNECTIVITY (2, unmanaged; internet 1) and NLA_INTERFACE
//!   (IF_TYPE_ETHERNET_CSMACD, the speed, the adapter's braced GUID as
//!   text). `dwSize` counts the set, the name and the blob; the length
//!   needed is 2 more with a name.
//! - NS_DNS, SVCID_HOSTNAME (any name, "localhost" too): one result, the
//!   host name as the name and the query string, no addresses.
//!   SVCID_INET_HOSTADDRBYNAME: the name's addresses as CSADDR_INFOs
//!   (a local AF_INET SOCKADDR of 0.0.0.0, the address remote, both 16
//!   bytes, SOCK_DGRAM, IPPROTO_UDP): the CSADDR_INFOs right after the
//!   set, then each one's two SOCKADDRs, a DWORD each and one more
//!   (pointer aligned), then the name and the query string. "localhost",
//!   no name and the host name are the host's (127.0.0.1; its own
//!   addresses), named by the host name. A name there is none of:
//!   WSAHOST_NOT_FOUND at Next (WSAEFAULT if its buffer is smaller than
//!   a set). `dwSize` is the set's alone.
//!
//! OTW's networks are its up network cards ("Network", "Network 2", ...).
//! An NS_DNS query with LUP_RETURN_BLOB has no hostent blob in OTW
//! (Windows puts one before the name). A name other than the host's is
//! looked up at the first Next, there and then (as gethostbyname).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::net::Ipv4Addr;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const SOCKET_ERROR: u32 = u32::MAX;
const WSA_INVALID_HANDLE: u32 = 6;
const WSA_INVALID_PARAMETER: u32 = 87;
const WSAEFAULT: u32 = 10014;
const WSAEINVAL: u32 = 10022;
const WSANOTINITIALISED: u32 = 10093;
const WSASERVICE_NOT_FOUND: u32 = 10108;
const WSA_E_NO_MORE: u32 = 10110;
const WSAHOST_NOT_FOUND: u32 = 11001;
const WSATRY_AGAIN: u32 = 11002;

const NS_ALL: u32 = 0;
const NS_DNS: u32 = 12;
const NS_NLA: u32 = 15;
pub const LUP_RETURN_NAME: u32 = 0x10;
pub const LUP_RETURN_ADDR: u32 = 0x100;
pub const LUP_RETURN_BLOB: u32 = 0x200;
pub const LUP_RETURN_ALL: u32 = 0xFF0;
/// What a result's flags choose among.
const RETURNS: u32 = 0xFF0;
const NLA_OUTPUT_FLAGS: u32 = 0x10;
/// An NLA_BLOB entry's size.
const NLA_ENTRY: usize = 1048;

/// SVCID_HOSTNAME and SVCID_INET_HOSTADDRBYNAME.
pub const SVCID_HOSTNAME: [u8; 16] = [0x00, 0xA8, 0x02, 0x00, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
pub const SVCID_INET_HOSTADDRBYNAME: [u8; 16] = [0x03, 0xA8, 0x02, 0x00, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WSALookupServiceBeginW" | "WSALookupServiceBeginA" => 3,
        "WSALookupServiceNextW" | "WSALookupServiceNextA" => 4,
        "WSALookupServiceEnd" => 1,
        "WSASetServiceW" | "WSASetServiceA" => 3,
        _ => return None,
    })
}

/// WSASetServiceW/A(query set, operation, flags) (#2197: VS Code's
/// Code.exe imports it), as measured (windows-oracle `vsc2197.c`, section
/// `wsasvc`, run 51809591962; Server 2025 and 2022, x86 and x64;
/// otw-win32-core's `nt6/testdata/vsc2197-windows.txt`): it registers
/// nothing anywhere. Before WSAStartup WSANOTINITIALISED; no query set
/// WSAEFAULT; NS_DNS, whatever the operation, set size or class,
/// ERROR_NOT_SUPPORTED; NS_NLA WSASERVICE_NOT_FOUND; NS_ALL WSAEINVAL
/// (Server 2022's; Server 2025 answers WSAEHOSTUNREACH); a namespace
/// there is none of WSANO_DATA. SOCKET_ERROR each time.
fn set_service(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: u64) -> u32 {
    const ERROR_NOT_SUPPORTED: u32 = 50;
    const WSANO_DATA: u32 = 11004;
    if !crate::win32::winsock::started(ctx) {
        return WSANOTINITIALISED;
    }
    if set == 0 {
        return WSAEFAULT;
    }
    let layout = Layout { ptr: memory.ptr_size() as usize };
    match memory.read_u32_at(set + layout.at("namespace") as u64).unwrap_or(0) {
        NS_DNS => ERROR_NOT_SUPPORTED,
        NS_NLA => WSASERVICE_NOT_FOUND,
        NS_ALL => WSAEINVAL,
        _ => WSANO_DATA,
    }
}

/// What a query asks.
#[derive(Clone, Debug, PartialEq)]
enum Asked {
    Networks,
    HostName,
    /// The addresses of a name (None or empty: the host's).
    Addresses(Option<String>),
}

/// One answer: a network, or a host and its addresses.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Network { name: String, adapter: String, speed_mbps: u32 },
    Host { name: String, addresses: Vec<Ipv4Addr> },
}

#[derive(Debug)]
struct Lookup {
    asked: Asked,
    flags: u32,
    /// The answers (looked up at the first Next), or the error Next gives.
    answers: Option<Result<Vec<Answer>, u32>>,
    given: usize,
}

#[derive(Debug, Default)]
struct Lookups {
    open: BTreeMap<u64, Lookup>,
    made: u64,
}

/// The networks the machine is on: its cards with a link and an address.
pub fn networks() -> Vec<Answer> {
    crate::win32::netcfg::cards()
        .iter()
        .filter(|card| card.link && card.address.is_some())
        .enumerate()
        .map(|(i, card)| Answer::Network {
            name: if i == 0 { "Network".to_string() } else { format!("Network {}", i + 1) },
            adapter: crate::win32::netcfg::guid(&card.mac),
            speed_mbps: card.speed.map_or(1000, |bps| (bps / 1_000_000).clamp(1, u64::from(u32::MAX)) as u32),
        })
        .collect()
}

/// The host's own addresses: its up cards'.
fn own_addresses() -> Vec<Ipv4Addr> {
    crate::win32::netcfg::cards().iter().filter(|card| card.link).filter_map(|card| card.address.map(|(a, _)| a)).collect()
}

/// A query's answers, `resolve` looking up a name not the host's.
fn answer(asked: &Asked, resolve: &dyn Fn(&str) -> Result<Vec<Ipv4Addr>, u32>) -> Result<Vec<Answer>, u32> {
    let host = crate::win32::netcfg::host_name();
    match asked {
        Asked::Networks => Ok(networks()),
        Asked::HostName => Ok(vec![Answer::Host { name: host, addresses: Vec::new() }]),
        Asked::Addresses(name) => {
            let name = name.as_deref().map(|n| n.trim().trim_end_matches('.')).unwrap_or("");
            let addresses = if name.is_empty() || name.eq_ignore_ascii_case(&host) {
                let own = own_addresses();
                if own.is_empty() { resolve(&host)? } else { own }
            } else if name.eq_ignore_ascii_case("localhost") {
                vec![Ipv4Addr::LOCALHOST]
            } else {
                let found = resolve(name)?;
                if found.is_empty() {
                    return Err(WSAHOST_NOT_FOUND);
                }
                return Ok(vec![Answer::Host { name: name.to_string(), addresses: found }]);
            };
            Ok(vec![Answer::Host { name: host, addresses }])
        }
    }
}

fn resolve(name: &str) -> Result<Vec<Ipv4Addr>, u32> {
    crate::win32::winsock::lookup_host(name).map_err(|_| WSATRY_AGAIN)
}

/// The WSAQUERYSET's fields' offsets for a pointer size.
struct Layout {
    ptr: usize,
}

impl Layout {
    fn size(&self) -> usize {
        if self.ptr == 8 { 120 } else { 60 }
    }
    /// (name, class, namespace, query, addresses count, addresses, flags, blob)
    fn at(&self, field: &str) -> usize {
        let wide = self.ptr == 8;
        match field {
            "name" => self.ptr,
            "class" => 2 * self.ptr,
            "namespace" => if wide { 40 } else { 20 },
            "query" => if wide { 80 } else { 40 },
            "csaddrs" => if wide { 88 } else { 44 },
            "csaddr" => if wide { 96 } else { 48 },
            "outflags" => if wide { 104 } else { 52 },
            "blob" => if wide { 112 } else { 56 },
            _ => unreachable!("{field}"),
        }
    }
}

fn align(n: usize, to: usize) -> usize {
    n.div_ceil(to) * to
}

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

fn put_ptr(bytes: &mut [u8], at: usize, value: u64, ptr: usize) {
    put(bytes, at, &value.to_le_bytes()[..ptr]);
}

fn text(text: &str, wide: bool) -> Vec<u8> {
    if wide {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    } else {
        text.bytes().chain([0]).collect()
    }
}

/// An NLA result's blob data: its connectivity, then its interface.
pub fn nla_blob(adapter: &str, speed_mbps: u32) -> Vec<u8> {
    let mut data = vec![0u8; 2 * NLA_ENTRY];
    let entry = NLA_ENTRY as u32;
    // NLA_CONNECTIVITY: NLA_NETWORK_UNMANAGED, internet 1 (as measured).
    for (i, v) in [3, entry, entry, 2, 1].into_iter().enumerate() {
        put(&mut data, 4 * i, &u32::to_le_bytes(v));
    }
    // NLA_INTERFACE: IF_TYPE_ETHERNET_CSMACD, the speed, the adapter.
    let at = NLA_ENTRY;
    for (i, v) in [1, entry, 0, 6, speed_mbps].into_iter().enumerate() {
        put(&mut data, at + 4 * i, &u32::to_le_bytes(v));
    }
    put(&mut data, at + 20, adapter.as_bytes());
    data
}

/// The result `answer` laid out at `base` as `flags` ask, and the length
/// it needs.
pub fn result_set(answer: &Answer, flags: u32, base: u64, ptr: usize, wide: bool) -> (Vec<u8>, usize) {
    let layout = Layout { ptr };
    let size = layout.size();
    let mut out = vec![0u8; size];
    let at = |offset: usize| base + offset as u64;
    match answer {
        Answer::Network { name, adapter, speed_mbps } => {
            put(&mut out, 0, &(size as u32).to_le_bytes());
            put(&mut out, layout.at("namespace"), &NS_NLA.to_le_bytes());
            put(&mut out, layout.at("outflags"), &NLA_OUTPUT_FLAGS.to_le_bytes());
            let mut extra = 0;
            if flags & LUP_RETURN_NAME != 0 {
                let name = text(name, wide);
                let room = align(name.len(), 8);
                let name_at = at(out.len());
                put_ptr(&mut out, layout.at("name"), name_at, ptr);
                out.extend_from_slice(&name);
                out.resize(size + room, 0);
                extra = if wide { 2 } else { 1 };
            }
            if flags & LUP_RETURN_BLOB != 0 {
                let data = nla_blob(adapter, *speed_mbps);
                let blob = out.len();
                put_ptr(&mut out, layout.at("blob"), at(blob), ptr);
                out.resize(blob + 2 * ptr, 0);
                put(&mut out, blob, &(data.len() as u32).to_le_bytes());
                let data_at = out.len();
                put_ptr(&mut out, blob + ptr, at(data_at), ptr);
                out.extend_from_slice(&data);
            }
            let total = out.len();
            put(&mut out, 0, &(total as u32).to_le_bytes());
            (out, total + extra)
        }
        Answer::Host { name, addresses } => {
            put(&mut out, 0, &(size as u32).to_le_bytes());
            put(&mut out, layout.at("namespace"), &NS_DNS.to_le_bytes());
            if flags & LUP_RETURN_ADDR != 0 && !addresses.is_empty() {
                let n = addresses.len();
                let csaddr = if ptr == 8 { 40 } else { 24 };
                let table = out.len();
                put(&mut out, layout.at("csaddrs"), &(n as u32).to_le_bytes());
                put_ptr(&mut out, layout.at("csaddr"), at(table), ptr);
                out.resize(table + n * csaddr, 0);
                for (i, address) in addresses.iter().enumerate() {
                    let local = out.len();
                    let mut sockaddrs = [0u8; 32];
                    sockaddrs[0] = 2; // AF_INET, 0.0.0.0:0
                    sockaddrs[16] = 2;
                    sockaddrs[20..24].copy_from_slice(&address.octets());
                    out.extend_from_slice(&sockaddrs);
                    let entry = table + i * csaddr;
                    put_ptr(&mut out, entry, at(local), ptr);
                    put(&mut out, entry + ptr, &16u32.to_le_bytes());
                    put_ptr(&mut out, entry + 2 * ptr, at(local + 16), ptr);
                    put(&mut out, entry + 3 * ptr, &16u32.to_le_bytes());
                    put(&mut out, entry + 4 * ptr, &2u32.to_le_bytes()); // SOCK_DGRAM
                    put(&mut out, entry + 4 * ptr + 4, &17u32.to_le_bytes()); // IPPROTO_UDP
                }
                // (A DWORD each and one more, as Windows leaves room.)
                let gap = out.len() + 4 * (n + 1);
                out.resize(align(gap, ptr), 0);
            }
            let name_text = text(name, wide);
            let name_at = at(out.len());
            put_ptr(&mut out, layout.at("name"), name_at, ptr);
            out.extend_from_slice(&name_text);
            let query_at = at(out.len());
            put_ptr(&mut out, layout.at("query"), query_at, ptr);
            out.extend_from_slice(&name_text);
            let total = out.len();
            (out, total)
        }
    }
}

fn fail(ctx: &ApiContext, code: u32, count: usize) -> Option<ApiOutcome> {
    crate::win32::winsock::set_last_error(ctx, code);
    Some(ApiOutcome::new(SOCKET_ERROR, count))
}

fn read_text(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> String {
    if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, at))
    } else {
        let mut bytes = Vec::new();
        while let Some(b) = memory.read_bytes_at(at + bytes.len() as u64, 1).and_then(|b| b.first().copied()) {
            if b == 0 || bytes.len() >= 1024 {
                break;
            }
            bytes.push(b);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    dispatch_resolving(ctx, memory, name, args, &resolve)
}

/// `dispatch`, a name not the host's looked up by `resolve`.
pub(crate) fn dispatch_resolving(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], resolve: &dyn Fn(&str) -> Result<Vec<Ipv4Addr>, u32>) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let ptr = memory.ptr_size() as usize;
    let wide = name.ends_with('W');
    if name.starts_with("WSASetService") {
        let code = set_service(ctx, memory, w(0));
        return fail(ctx, code, count);
    }
    if !crate::win32::winsock::started(ctx) {
        return fail(ctx, WSANOTINITIALISED, count);
    }
    match name {
        // (query set, flags, &handle)
        "WSALookupServiceBeginW" | "WSALookupServiceBeginA" => {
            let (set, flags, out) = (w(0), args[1], w(2));
            if set == 0 || out == 0 {
                return fail(ctx, WSAEFAULT, count);
            }
            let layout = Layout { ptr };
            let field = |memory: &mut dyn GuestMemory, f: &str| memory.read_u32_at(set + layout.at(f) as u64).unwrap_or(0);
            let read_ptr = |memory: &mut dyn GuestMemory, f: &str| {
                let bytes = memory.read_bytes_at(set + layout.at(f) as u64, ptr).unwrap_or_default();
                bytes.iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b))
            };
            if (memory.read_u32_at(set).unwrap_or(0) as usize) < layout.size() {
                return fail(ctx, WSAEINVAL, count);
            }
            let asked = match field(memory, "namespace") {
                NS_NLA => Asked::Networks,
                NS_DNS | NS_ALL => {
                    let class = read_ptr(memory, "class");
                    if class == 0 {
                        return fail(ctx, WSA_INVALID_PARAMETER, count);
                    }
                    let class = memory.read_bytes_at(class, 16).unwrap_or_default();
                    let instance = read_ptr(memory, "name");
                    let instance = (instance != 0).then(|| read_text(memory, instance, wide));
                    if class == SVCID_HOSTNAME {
                        Asked::HostName
                    } else if class == SVCID_INET_HOSTADDRBYNAME {
                        Asked::Addresses(instance)
                    } else {
                        return fail(ctx, WSASERVICE_NOT_FOUND, count);
                    }
                }
                _ => return fail(ctx, WSASERVICE_NOT_FOUND, count),
            };
            let handle = {
                let mut shared = ctx.shared.borrow_mut();
                let lookups = shared.ext.get_mut::<Lookups>();
                lookups.made += 1;
                let handle = 0x0D13_2000 + 8 * lookups.made;
                lookups.open.insert(handle, Lookup { asked, flags, answers: None, given: 0 });
                handle
            };
            let _ = memory.write_bytes_at(out, &handle.to_le_bytes()[..ptr]);
            crate::win32::winsock::set_last_error(ctx, 0);
            Some(ApiOutcome::new(0, count))
        }
        // (handle, flags, &length, results)
        "WSALookupServiceNextW" | "WSALookupServiceNextA" => {
            let (handle, flags, length, buffer) = (w(0), args[1], w(2), w(3));
            let pending = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(lookup) = shared.ext.get_mut::<Lookups>().open.get_mut(&handle) else {
                    drop(shared);
                    return fail(ctx, WSA_INVALID_HANDLE, count);
                };
                lookup.answers.is_none().then(|| lookup.asked.clone())
            };
            // (Looked up without holding the process's state.)
            let looked = pending.map(|asked| answer(&asked, resolve));
            let (found, begun) = {
                let mut shared = ctx.shared.borrow_mut();
                let lookup = shared.ext.get_mut::<Lookups>().open.get_mut(&handle).expect("open");
                if let Some(looked) = looked {
                    lookup.answers = Some(looked);
                }
                let found = match lookup.answers.as_ref().expect("looked up") {
                    Err(code) => Err(*code),
                    Ok(answers) => answers.get(lookup.given).cloned().ok_or(WSA_E_NO_MORE),
                };
                (found, lookup.flags)
            };
            let room = if length == 0 { 0 } else { memory.read_u32_at(length).unwrap_or(0) as usize };
            let answer = match found {
                Ok(answer) => answer,
                // (Less room than a set is WSAEFAULT before a name
                // there is none of is told.)
                Err(code) if code != WSA_E_NO_MORE && room < Layout { ptr }.size() => return fail(ctx, WSAEFAULT, count),
                Err(code) => return fail(ctx, code, count),
            };
            let flags = if flags & RETURNS != 0 { flags } else { begun };
            let (bytes, needed) = result_set(&answer, flags, buffer, ptr, wide);
            if length == 0 || buffer == 0 || room < needed {
                if length != 0 {
                    let _ = memory.write_u32_at(length, needed as u32);
                }
                return fail(ctx, WSAEFAULT, count);
            }
            if memory.write_bytes_at(buffer, &bytes).is_none() {
                return fail(ctx, WSAEFAULT, count);
            }
            if let Some(lookup) = ctx.shared.borrow_mut().ext.get_mut::<Lookups>().open.get_mut(&handle) {
                lookup.given += 1;
            }
            crate::win32::winsock::set_last_error(ctx, 0);
            Some(ApiOutcome::new(0, count))
        }
        _ => {
            let handle = w(0);
            let ended = ctx.shared.borrow_mut().ext.get_mut::<Lookups>().open.remove(&handle).is_some();
            if !ended {
                return fail(ctx, WSA_INVALID_HANDLE, count);
            }
            crate::win32::winsock::set_last_error(ctx, 0);
            Some(ApiOutcome::new(0, count))
        }
    }
}
