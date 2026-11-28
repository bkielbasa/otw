//! IPHLPAPI's adapters and change notifications, and DNSAPI's queries.
//!
//! OTW's network interfaces, addresses and routes do not change while a
//! program runs, so a registration for their changes is a handle that is
//! only told of the initial state (when it asks for that). DNS queries go
//! to the resolver OTW's sockets use, which answers address (A) queries;
//! other record types it cannot ask for, and says so
//! (DNS_ERROR_RCODE_NOT_IMPLEMENTED).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

use super::new_handle;
use crate::win32::{ApiContext, GuestMemory};

const NO_ERROR: u64 = 0;
const ERROR_INVALID_HANDLE: u64 = 6;
const ERROR_INVALID_PARAMETER: u64 = 87;
const ERROR_BUFFER_OVERFLOW: u64 = 111;
const ERROR_NO_DATA: u64 = 232;
const DNS_ERROR_RCODE_NAME_ERROR: u64 = 9003;
const DNS_ERROR_RCODE_NOT_IMPLEMENTED: u64 = 9004;

const AF_UNSPEC: u32 = 0;
const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;
/// MibInitialNotification.
const INITIAL_NOTIFICATION: u32 = 3;
const DNS_TYPE_A: u32 = 1;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NotifyIpInterfaceChange" | "NotifyUnicastIpAddressChange" | "NotifyRouteChange2" => 5,
        "CancelMibChangeNotify2" => 1,
        "DnsQuery_A" | "DnsQuery_W" | "DnsQuery_UTF8" => 6,
        "DnsRecordListFree" | "DnsFree" => 2,
        "GetAdaptersAddresses" => 5,
        _ => return None,
    })
}

/// DNS_CHARSET of a DnsQuery: Unicode 1, UTF-8 2, ANSI 3.
fn charset(name: &str) -> u32 {
    match name {
        "DnsQuery_W" => 1,
        "DnsQuery_UTF8" => 2,
        _ => 3,
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // (family, callback, context, initial notification, &handle)
        "NotifyIpInterfaceChange" | "NotifyUnicastIpAddressChange" | "NotifyRouteChange2" => {
            if !matches!(p(0), AF_UNSPEC | AF_INET | AF_INET6) || a[1] == 0 || p(4) == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().nt6.ip_changes.insert(handle, (a[1], a[2]));
            let _ = memory.write_ptr(p(4), handle as u64);
            if p(3) != 0 {
                // (context, row, type): no row for the initial one.
                let _ = memory.call_guest_wide(a[1] as u32, &[a[2], 0, INITIAL_NOTIFICATION as u64]);
            }
            NO_ERROR
        }
        "CancelMibChangeNotify2" => {
            if ctx.shared.borrow_mut().nt6.ip_changes.remove(&p(0)).is_none() {
                return Some(ERROR_INVALID_HANDLE);
            }
            NO_ERROR
        }
        // (family, flags, reserved, buffer, &size)
        "GetAdaptersAddresses" => {
            if !matches!(p(0), AF_UNSPEC | AF_INET | AF_INET6) || p(4) == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            // OTW's network is IPv4: no adapter has an IPv6 address.
            if p(0) == AF_INET6 {
                return Some(ERROR_NO_DATA);
            }
            let adapters = adapters(crate::win32::winsock::local_ipv4());
            let size = memory.ptr_size();
            let needed = adapter_addresses(&adapters, 0, size, p(1)).len() as u32;
            let room = memory.read_u32(p(4)).unwrap_or(0);
            let _ = memory.write_u32(p(4), needed);
            if p(3) == 0 || room < needed {
                return Some(ERROR_BUFFER_OVERFLOW);
            }
            let bytes = adapter_addresses(&adapters, p(3), size, p(1));
            let _ = memory.write_bytes(p(3), &bytes);
            NO_ERROR
        }
        // (name, type, options, servers, &results, reserved)
        "DnsQuery_A" | "DnsQuery_W" | "DnsQuery_UTF8" => {
            let wide = name == "DnsQuery_W";
            let query = if wide {
                super::read_text(memory, p(0), true)
            } else {
                String::from_utf8_lossy(&crate::win32::read_cstr(memory, p(0))).into_owned()
            };
            if query.is_empty() || p(4) == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let _ = memory.write_ptr(p(4), 0);
            if p(1) & 0xFFFF != DNS_TYPE_A {
                return Some(DNS_ERROR_RCODE_NOT_IMPLEMENTED);
            }
            let addresses = crate::win32::winsock::resolve_host(query.trim_end_matches('.'));
            if addresses.is_empty() {
                return Some(DNS_ERROR_RCODE_NAME_ERROR);
            }
            let first = address_records(ctx, memory, &query, &addresses, charset(name));
            let _ = memory.write_ptr(p(4), first as u64);
            NO_ERROR
        }
        // (records, free type): DnsFreeFlat 0, DnsFreeRecordList 1,
        // DnsFreeParsedMessageFields 2.
        "DnsRecordListFree" | "DnsFree" => {
            if p(1) == 1 || name == "DnsRecordListFree" {
                free_records(ctx, memory, p(0));
            } else if p(0) != 0 {
                ctx.shared.borrow_mut().heap.free(p(0));
            }
            0
        }
        _ => return None,
    })
}

/// A network adapter, as IP Helper describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub index: u32,
    /// IF_TYPE_ETHERNET_CSMACD 6, IF_TYPE_SOFTWARE_LOOPBACK 24.
    pub kind: u32,
    pub guid: &'static str,
    pub description: &'static str,
    pub friendly: &'static str,
    pub mac: [u8; 6],
    pub mtu: u32,
    pub speed: u64,
    pub address: Ipv4Addr,
    pub prefix: u8,
}

/// The machine's adapters: its network's (when it has one; OTW does not
/// know its prefix or gateway, and gives a /24) and the loopback one.
pub fn adapters(local: Option<Ipv4Addr>) -> Vec<Adapter> {
    let mut list = Vec::new();
    if let Some(address) = local {
        list.push(Adapter {
            index: 2,
            kind: 6,
            guid: "{7B5D3F2A-4C1E-4E8B-9A6D-0F1E2D3C4B5A}",
            description: "OTW Network Adapter",
            friendly: "Ethernet",
            mac: [0x52, 0x54, 0x00, 0x12, 0x34, 0x56],
            mtu: 1500,
            speed: 1_000_000_000,
            address,
            prefix: 24,
        });
    }
    list.push(Adapter {
        index: 1,
        kind: 24,
        guid: "{6C9E1B4D-2F3A-4B5C-8D7E-1A2B3C4D5E6F}",
        description: "Software Loopback Interface 1",
        friendly: "Loopback Pseudo-Interface 1",
        mac: [0; 6],
        mtu: u32::MAX,
        speed: 1_073_741_824,
        address: Ipv4Addr::LOCALHOST,
        prefix: 8,
    });
    list
}

/// IP_ADAPTER_ADDRESSES_LH entries for `adapters` at `base`, each with its
/// unicast address (unless GAA_FLAG_SKIP_UNICAST) and its strings, in
/// the process's layout (`size`: pointer size).
pub fn adapter_addresses(adapters: &[Adapter], base: u32, size: u32, flags: u32) -> Vec<u8> {
    let wide = size == 8;
    let (entry, unicast) = if wide { (448u32, 64u32) } else { (376, 48) };
    let mut out: Vec<u8> = Vec::new();
    let put = |out: &mut Vec<u8>, at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    let ptr = |value: u32| -> Vec<u8> { (value as u64).to_le_bytes()[..size as usize].to_vec() };
    // Offsets of the fields, 64-bit then 32-bit.
    let o = |x64: usize, x86: usize| if wide { x64 } else { x86 };
    let mut previous_next: Option<usize> = None;
    for adapter in adapters {
        let start = (out.len() + 7) & !7;
        out.resize(start + entry as usize, 0);
        let at = |offset: usize| start + offset;
        if let Some(next) = previous_next {
            put(&mut out, next, &ptr(base + start as u32));
        }
        previous_next = Some(at(o(8, 8)));
        put(&mut out, at(0), &entry.to_le_bytes());
        put(&mut out, at(4), &adapter.index.to_le_bytes());
        put(&mut out, at(o(80, 44)), &adapter.mac);
        put(&mut out, at(o(88, 52)), &(if adapter.kind == 24 { 0u32 } else { 6 }).to_le_bytes());
        // IP_ADAPTER_DHCP_ENABLED | IP_ADAPTER_IPV4_ENABLED (and
        // IP_ADAPTER_DDNS_ENABLED for the network's).
        put(&mut out, at(o(92, 56)), &(if adapter.kind == 24 { 0x80u32 } else { 0x85 }).to_le_bytes());
        put(&mut out, at(o(96, 60)), &adapter.mtu.to_le_bytes());
        put(&mut out, at(o(100, 64)), &adapter.kind.to_le_bytes());
        put(&mut out, at(o(104, 68)), &1u32.to_le_bytes()); // IfOperStatusUp
        put(&mut out, at(o(112, 76)), &adapter.index.to_le_bytes()); // ZoneIndices[0]
        put(&mut out, at(o(184, 144)), &adapter.speed.to_le_bytes());
        put(&mut out, at(o(192, 152)), &adapter.speed.to_le_bytes());
        put(&mut out, at(o(216, 168)), &(if adapter.kind == 24 { 75u32 } else { 25 }).to_le_bytes()); // Ipv4Metric
        // NET_LUID: the interface type in bits 48-63, an index from 24.
        let luid = (adapter.kind as u64) << 48 | (adapter.index as u64) << 24;
        put(&mut out, at(o(224, 176)), &luid.to_le_bytes());
        put(&mut out, at(o(268, 212)), &1u32.to_le_bytes()); // NET_IF_CONNECTION_DEDICATED
        // The unicast address and its SOCKADDR_IN.
        if flags & 1 == 0 {
            let address = out.len() as u32;
            out.resize((address + unicast + 16) as usize, 0);
            put(&mut out, at(o(24, 16)), &ptr(base + address));
            let a = address as usize;
            put(&mut out, a, &unicast.to_le_bytes());
            put(&mut out, a + o(16, 12), &ptr(base + address + unicast));
            put(&mut out, a + o(24, 16), &16u32.to_le_bytes());
            // IpPrefixOriginDhcp/Manual, IpSuffixOriginDhcp, IpDadStatePreferred.
            let origin: u32 = if adapter.kind == 24 { 2 } else { 3 };
            put(&mut out, a + o(32, 20), &origin.to_le_bytes());
            put(&mut out, a + o(36, 24), &origin.to_le_bytes());
            put(&mut out, a + o(40, 28), &4u32.to_le_bytes());
            for offset in [o(44, 32), o(48, 36), o(52, 40)] {
                put(&mut out, a + offset, &u32::MAX.to_le_bytes()); // infinite lifetimes
            }
            out[a + o(56, 44)] = adapter.prefix;
            let s = (address + unicast) as usize;
            put(&mut out, s, &2u16.to_le_bytes());
            put(&mut out, s + 4, &adapter.address.octets());
        }
        // The strings: the adapter's name (ANSI), DNS suffix, description and
        // friendly name (UTF-16).
        let text = |out: &mut Vec<u8>, field: usize, bytes: Vec<u8>| {
            let at_text = (out.len() + 1) & !1;
            out.resize(at_text, 0);
            out.extend_from_slice(&bytes);
            put(out, field, &ptr(base + at_text as u32));
        };
        text(&mut out, at(o(16, 12)), [adapter.guid.as_bytes(), &[0]].concat());
        let utf16 = |t: &str| t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        text(&mut out, at(o(56, 32)), utf16(""));
        text(&mut out, at(o(64, 36)), utf16(adapter.description));
        text(&mut out, at(o(72, 40)), utf16(adapter.friendly));
    }
    out
}

/// DNS_RECORD fields' offsets: pNext, pName, wType, wDataLength, Flags,
/// dwTtl, Data; and the size allocated for a record.
fn record_layout(size: u32) -> ([u32; 7], u32) {
    if size == 8 { ([0, 8, 16, 18, 20, 24, 32], 64) } else { ([0, 4, 8, 10, 12, 16, 24], 48) }
}

/// A list of A records for `query`, with the name in the character set
/// asked in. The resolver gives no times to live: the records are not to
/// be kept (0).
fn address_records(ctx: &ApiContext, memory: &mut dyn GuestMemory, query: &str, addresses: &[Ipv4Addr], charset: u32) -> u32 {
    let size = memory.ptr_size();
    let (at, record_size) = record_layout(size);
    let mut next = 0u32;
    for address in addresses.iter().rev() {
        let name_bytes: Vec<u8> = match charset {
            1 => query.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect(),
            2 => [query.as_bytes(), &[0]].concat(),
            _ => [crate::win32::unicode::string_to_ansi(query).as_slice(), &[0]].concat(),
        };
        let record = super::alloc(ctx, record_size + name_bytes.len() as u32);
        let _ = memory.write_bytes(record, &vec![0u8; record_size as usize]);
        let _ = memory.write_bytes(record + record_size, &name_bytes);
        let _ = memory.write_ptr(record + at[0], next as u64);
        let _ = memory.write_ptr(record + at[1], (record + record_size) as u64);
        let _ = memory.write_bytes(record + at[2], &(DNS_TYPE_A as u16).to_le_bytes());
        let _ = memory.write_bytes(record + at[3], &4u16.to_le_bytes());
        // Section DNSREC_ANSWER (1), the character set in bits 3-4.
        let _ = memory.write_u32(record + at[4], 1 | charset << 3);
        let _ = memory.write_u32(record + at[5], 0);
        let _ = memory.write_bytes(record + at[6], &address.octets());
        next = record;
    }
    next
}

fn free_records(ctx: &ApiContext, memory: &mut dyn GuestMemory, first: u32) {
    let mut record = first;
    for _ in 0..1024 {
        if record == 0 {
            break;
        }
        let next = memory.read_ptr(record).unwrap_or(0) as u32;
        ctx.shared.borrow_mut().heap.free(record);
        record = next;
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, x64};
    use super::*;

    #[test]
    fn change_notifications_are_handles_to_cancel() {
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "NotifyIpInterfaceChange", &[AF_UNSPEC as u64, 0x5000, 0x77, 0, 0x100]), NO_ERROR);
        let handle = memory.read_u64(0x100).unwrap();
        assert_ne!(handle, 0);
        assert_eq!(call(&ctx, &mut memory, "NotifyIpInterfaceChange", &[5, 0x5000, 0x77, 0, 0x100]), ERROR_INVALID_PARAMETER);
        assert_eq!(call(&ctx, &mut memory, "NotifyRouteChange2", &[AF_INET as u64, 0, 0x77, 0, 0x100]), ERROR_INVALID_PARAMETER);
        assert_eq!(call(&ctx, &mut memory, "CancelMibChangeNotify2", &[handle]), NO_ERROR);
        assert_eq!(call(&ctx, &mut memory, "CancelMibChangeNotify2", &[handle]), ERROR_INVALID_HANDLE);
    }

    #[test]
    fn dns_answers_addresses_only() {
        let (ctx, mut memory) = x64();
        let _ = memory.write_bytes(0x100, b"127.0.0.1\0");
        assert_eq!(call(&ctx, &mut memory, "DnsQuery_A", &[0x100, 1, 0, 0, 0x200, 0]), NO_ERROR);
        let record = memory.read_u64(0x200).unwrap() as u32;
        assert_ne!(record, 0);
        assert_eq!(memory.read_u64(record), Some(0)); // the only one
        assert_eq!(memory.read_bytes(record + 16, 4).unwrap(), [1, 0, 4, 0]);
        assert_eq!(memory.read_u32(record + 20), Some(1 | 3 << 3));
        assert_eq!(memory.read_bytes(record + 32, 4).unwrap(), [127, 0, 0, 1]);
        let name = memory.read_u64(record + 8).unwrap() as u32;
        assert_eq!(crate::win32::read_cstr(&mut memory, name), b"127.0.0.1");
        assert_eq!(call(&ctx, &mut memory, "DnsRecordListFree", &[record as u64, 1]), 0);
        // HTTPS (65) records: not asked for.
        assert_eq!(call(&ctx, &mut memory, "DnsQuery_A", &[0x100, 65, 0, 0, 0x200, 0]), DNS_ERROR_RCODE_NOT_IMPLEMENTED);
        assert_eq!(memory.read_u64(0x200), Some(0));
        assert_eq!(call(&ctx, &mut memory, "DnsQuery_A", &[0, 1, 0, 0, 0x200, 0]), ERROR_INVALID_PARAMETER);
    }

    #[test]
    fn adapters_are_linked_with_their_addresses() {
        let list = adapters(Some(Ipv4Addr::new(10, 0, 2, 15)));
        assert_eq!(list.len(), 2);
        let base = 0x10_0000u32;
        let bytes = adapter_addresses(&list, base, 8, 0);
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        assert_eq!(u32_at(0), 448);
        assert_eq!(u32_at(100), 6); // Ethernet
        assert_eq!(u32_at(104), 1); // up
        let second = (u64_at(8) - base as u64) as usize;
        assert_eq!(u32_at(second + 100), 24); // the loopback adapter
        assert_eq!(u64_at(second + 8), 0);
        let unicast = (u64_at(24) - base as u64) as usize;
        let sockaddr = (u64_at(unicast + 16) - base as u64) as usize;
        assert_eq!(&bytes[sockaddr..sockaddr + 8], &[2, 0, 0, 0, 10, 0, 2, 15]);
        assert_eq!(bytes[unicast + 56], 24);
        let friendly = (u64_at(72) - base as u64) as usize;
        assert_eq!(&bytes[friendly..friendly + 4], &[b'E', 0, b't', 0]);
        // Without a network, only the loopback adapter; without unicast
        // addresses when asked.
        assert_eq!(adapters(None).len(), 1);
        let skip = adapter_addresses(&adapters(None), base, 8, 1);
        assert_eq!(u64::from_le_bytes(skip[24..32].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(adapter_addresses(&list, base, 4, 0)[0..4].try_into().unwrap()), 376);
    }

    #[test]
    fn adapters_ask_for_room_first() {
        let (ctx, mut memory) = x64();
        let _ = memory.write_u32(0x100, 16);
        assert_eq!(call(&ctx, &mut memory, "GetAdaptersAddresses", &[0, 0, 0, 0x1000, 0x100]), ERROR_BUFFER_OVERFLOW);
        let needed = memory.read_u32(0x100).unwrap();
        assert!(needed >= 448);
        assert_eq!(call(&ctx, &mut memory, "GetAdaptersAddresses", &[0, 0, 0, 0x1000, 0x100]), NO_ERROR);
        assert_eq!(call(&ctx, &mut memory, "GetAdaptersAddresses", &[23, 0, 0, 0x1000, 0x100]), ERROR_NO_DATA);
    }

    #[test]
    fn records_have_the_32_bit_layout_too() {
        let ctx = ApiContext::default();
        let mut memory = super::super::testing::Sparse::new(4);
        let first = address_records(&ctx, &mut memory, "host", &[Ipv4Addr::new(1, 2, 3, 4), Ipv4Addr::new(5, 6, 7, 8)], 1);
        let second = memory.read_u32(first).unwrap();
        assert_ne!(second, 0);
        assert_eq!(memory.read_bytes(first + 24, 4).unwrap(), [1, 2, 3, 4]);
        assert_eq!(memory.read_bytes(second + 24, 4).unwrap(), [5, 6, 7, 8]);
        let name = memory.read_u32(first + 4).unwrap();
        assert_eq!(super::super::testing::read_wide(&mut memory, name), "host");
    }
}
