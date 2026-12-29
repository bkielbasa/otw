//! IPHLPAPI's adapters and change notifications, and DNSAPI's queries.
//!
//! The adapters are the kernel's network cards (`netcfg::cards`), with
//! the settings Settings keeps, and the loopback one. A registration for
//! their changes is a handle that is only told of the initial state (when
//! it asks for that, on a thread of its own, as Windows does). DNS queries go
//! to the resolver OTW's sockets use, which answers address (A) queries;
//! other record types it cannot ask for, and says so
//! (DNS_ERROR_RCODE_NOT_IMPLEMENTED).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

use super::new_handle;
use crate::platform::netcard::CardStatus;
use crate::win32::netcfg::{self, status, watch::{self, Target, Topic}};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const NO_ERROR: u64 = 0;
const ERROR_INVALID_HANDLE: u64 = 6;
const ERROR_INVALID_PARAMETER: u64 = 87;
const ERROR_BUFFER_OVERFLOW: u64 = 111;
const ERROR_NO_DATA: u64 = 232;
const DNS_ERROR_RCODE_SERVER_FAILURE: u64 = 9002;
const DNS_ERROR_RCODE_NAME_ERROR: u64 = 9003;
const DNS_ERROR_RCODE_NOT_IMPLEMENTED: u64 = 9004;

const AF_UNSPEC: u32 = 0;
const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;
/// MibInitialNotification.
const INITIAL_NOTIFICATION: u32 = 3;
/// MibParameterNotification.
const PARAMETER_NOTIFICATION: u32 = 0;
const DNS_TYPE_A: u32 = 1;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NotifyIpInterfaceChange" | "NotifyUnicastIpAddressChange" | "NotifyRouteChange2" => 5,
        "CancelMibChangeNotify2" | "OTW_IpChangeCallbacks" | "GetNetworkConnectivityHint" | "CancelIPChangeNotify" => 1,
        "NotifyAddrChange" => 2,
        "NotifyNetworkConnectivityHintChange" => 4,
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
            // (&handle whole: a 64-bit program's may be above 4 GiB, #2028.)
            if !matches!(p(0), AF_UNSPEC | AF_INET | AF_INET6) || a[1] == 0 || a[4] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().nt6.ip_changes.insert(handle, (a[1], a[2]));
            let _ = memory.write_ptr_at(a[4], handle as u64);
            // Later changes (a cable out or in, a new lease): the callback
            // with a row naming the first card, MibParameterNotification,
            // on the process's network thread (#577). Firefox looks at
            // its adapters again then, and goes offline without a link.
            let family = if p(0) == AF_UNSPEC { AF_INET } else { p(0) };
            let row = changed_row(ctx, memory, name, family);
            let target = Target::Call { function: a[1], args: vec![a[2], u64::from(row), u64::from(PARAMETER_NOTIFICATION)] };
            watch::add(ctx, memory, Topic::Addresses, target, u64::from(handle), false);
            if p(3) != 0 {
                // The initial notification comes on another thread, as on
                // Windows (a thread-pool thread), not inside this call.
                // Firefox's callback takes a lock that its first thread may
                // hold: made here, on a thread that cannot come off the CPU
                // inside a callback, it waited for good for the first thread
                // under it (#225).
                let start = ctx.builtin_proc("OTW_IpChangeCallbacks");
                if start == 0 || crate::win32::callback_stacks::thread(ctx, memory, start, handle).is_none() {
                    initial_notification(ctx, memory, handle);
                }
            }
            NO_ERROR
        }
        // The thread a registration's initial notification is made on: it
        // goes on in the callback itself, which returns to where the thread
        // ends. Made from here instead (a call into the program inside this
        // one), the callback ran at a callback level of its own thread,
        // where a thread cannot come off the CPU: when it waited for a lock
        // the first thread held, run nested under it, neither went on
        // (#231).
        "OTW_IpChangeCallbacks" => {
            let Some((callback, context)) = ctx.shared.borrow().nt6.ip_changes.get(&p(0)).copied() else { return Some(0) };
            let args = [context, 0, INITIAL_NOTIFICATION as u64];
            // It returns to where the thread ends.
            let entered = crate::win32::own_code::start(memory).is_some_and(|start| crate::win32::own_code::enter(memory, start, callback, &args, start.end));
            if !entered {
                initial_notification(ctx, memory, p(0));
            }
            0
        }
        "CancelMibChangeNotify2" => {
            let watched = !watch::remove(ctx, a[0], None).is_empty();
            if ctx.shared.borrow_mut().nt6.ip_changes.remove(&p(0)).is_none() && !watched {
                return Some(ERROR_INVALID_HANDLE);
            }
            NO_ERROR
        }
        // (&hint): NL_NETWORK_CONNECTIVITY_HINT, the network as the
        // internet check found it, and its cost (#577, #574).
        "GetNetworkConnectivityHint" => {
            if a[0] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let _ = memory.write_bytes_at(a[0], &status::now().hint().bytes());
            NO_ERROR
        }
        // (callback, context, initial notification, &handle): the
        // callback gets (context, the hint by value) at each change, on
        // the process's network thread (`netcfg::watch`).
        "NotifyNetworkConnectivityHintChange" => {
            if a[0] == 0 || a[3] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let handle = new_handle(ctx);
            let copy = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
            let target = Target::Hint { callback: a[0], context: a[1], copy };
            watch::add(ctx, memory, Topic::Hint, target, u64::from(handle), p(2) & 0xFF != 0);
            let _ = memory.write_ptr_at(a[3], u64::from(handle));
            NO_ERROR
        }
        // (&handle, overlapped): with an OVERLAPPED, its event is set at
        // the next change of address (ERROR_IO_PENDING now); with
        // neither, the call returns at that change.
        // (Both pointers whole: a 64-bit program's may be above 4 GiB,
        // #2024.)
        "NotifyAddrChange" => addr_change(ctx, memory, a[0], a[1]),
        // (overlapped): a NotifyAddrChange given it is called off; its
        // OVERLAPPED completes as cancelled.
        "CancelIPChangeNotify" => {
            if a[0] == 0 || watch::remove(ctx, a[0], Some(Topic::Addresses)).is_empty() {
                return Some(0);
            }
            let size = u64::from(memory.ptr_size());
            let _ = memory.write_ptr_at(a[0], STATUS_CANCELLED);
            let event = memory.read_ptr_at(a[0] + 2 * size + 8).unwrap_or(0) as u32;
            if event != 0 {
                win32(ctx, memory, "SetEvent", &[event]);
            }
            1
        }
        // (family, flags, reserved, buffer, &size)
        "GetAdaptersAddresses" => {
            if !matches!(p(0), AF_UNSPEC | AF_INET | AF_INET6) || a[4] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            // OTW's network is IPv4: no adapter has an IPv6 address.
            if p(0) == AF_INET6 {
                return Some(ERROR_NO_DATA);
            }
            let adapters = adapters();
            let size = memory.ptr_size();
            let needed = adapter_addresses(&adapters, 0u32, size, p(1)).len() as u32;
            let room = memory.read_u32_at(a[4]).unwrap_or(0);
            let _ = memory.write_u32_at(a[4], needed);
            if a[3] == 0 || room < needed {
                return Some(ERROR_BUFFER_OVERFLOW);
            }
            // (The buffer whole, and the entries' pointers into it.)
            let bytes = adapter_addresses(&adapters, a[3], size, p(1));
            let _ = memory.write_bytes_at(a[3], &bytes);
            NO_ERROR
        }
        // (name, type, options, servers, &results, reserved)
        "DnsQuery_A" | "DnsQuery_W" | "DnsQuery_UTF8" => {
            let wide = name == "DnsQuery_W";
            let query = if wide {
                super::read_text_at(memory, a[0], true)
            } else {
                String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, a[0])).into_owned()
            };
            if query.is_empty() || a[4] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let _ = memory.write_ptr_at(a[4], 0);
            if p(1) & 0xFFFF != DNS_TYPE_A {
                return Some(DNS_ERROR_RCODE_NOT_IMPLEMENTED);
            }
            // DNS over HTTPS required and not reached (#526): measured,
            // DNS_ERROR_RCODE_SERVER_FAILURE.
            // (Asked of the name servers without the process's lock, as
            // getaddrinfo is: it held it for the whole lookup, #1706.)
            let host = query.trim_end_matches('.').to_string();
            let Ok(addresses) = crate::win32::slow::blocking(ctx, move || crate::win32::winsock::lookup_host(&host)) else {
                return Some(DNS_ERROR_RCODE_SERVER_FAILURE);
            };
            if addresses.is_empty() {
                return Some(DNS_ERROR_RCODE_NAME_ERROR);
            }
            let first = address_records(ctx, memory, &query, &addresses, charset(name));
            let _ = memory.write_ptr_at(a[4], first as u64);
            NO_ERROR
        }
        // (records, free type): DnsFreeFlat 0, DnsFreeRecordList 1,
        // DnsFreeParsedMessageFields 2.
        // OTW's records and blocks are below 4 GiB: a pointer above is
        // none of them, though its low half may be one, which stays (OTW's
        // choice: Windows documents only its own, #2028).
        "DnsRecordListFree" | "DnsFree" => {
            let Ok(first) = u32::try_from(a[0]) else { return Some(0) };
            if p(1) == 1 || name == "DnsRecordListFree" {
                free_records(ctx, memory, first);
            } else if first != 0 {
                ctx.shared.borrow_mut().heap.free(first);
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
    pub guid: String,
    pub description: String,
    pub friendly: String,
    pub mac: [u8; 6],
    pub mtu: u32,
    pub speed: u64,
    /// Its address and prefix length (none yet: no lease, no cable).
    pub address: Option<(Ipv4Addr, u8)>,
    pub gateway: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
    pub dhcp: bool,
    pub dhcp_server: Option<Ipv4Addr>,
    pub suffix: String,
    /// Connected (a link, for a card).
    pub up: bool,
    /// Frames received and sent.
    pub received: u64,
    pub sent: u64,
}

impl Adapter {
    /// NET_LUID: the interface type in bits 48-63, an index from 24.
    pub fn luid(&self) -> u64 {
        (self.kind as u64) << 48 | (self.index as u64) << 24
    }

    /// Its interface name (ConvertInterfaceLuidToName): "ethernet_32768".
    pub fn name(&self) -> String {
        if self.kind == 24 { "loopback_0".to_string() } else { format!("ethernet_{}", 32766 + self.index) }
    }

    pub fn loopback(&self) -> bool {
        self.kind == 24
    }
}

/// The interface index of the first card (the loopback one is 1).
pub const FIRST_CARD: u32 = 2;

/// The adapters of `cards` (each with its DNS suffix, `suffix` of its
/// GUID) and the loopback one, last.
pub fn adapters_of(cards: &[CardStatus], suffix: &dyn Fn(&str) -> String) -> Vec<Adapter> {
    let mut list = Vec::new();
    for (i, card) in cards.iter().enumerate() {
        let guid = netcfg::guid(&card.mac);
        list.push(Adapter {
            index: FIRST_CARD + i as u32,
            kind: 6,
            description: format!("OTW {} Network Adapter", card.driver),
            friendly: if i == 0 { "Ethernet".to_string() } else { format!("Ethernet {}", i + 1) },
            suffix: suffix(&guid),
            guid,
            mac: card.mac,
            mtu: 1500,
            speed: card.speed.unwrap_or(1_000_000_000),
            address: card.address,
            gateway: card.gateway,
            dns: card.dns.clone(),
            dhcp: card.dhcp,
            dhcp_server: card.dhcp_server,
            up: card.link && card.address.is_some(),
            received: card.received,
            sent: card.sent,
        });
    }
    list.push(Adapter {
        index: 1,
        kind: 24,
        guid: "{6C9E1B4D-2F3A-4B5C-8D7E-1A2B3C4D5E6F}".into(),
        description: "Software Loopback Interface 1".into(),
        friendly: "Loopback Pseudo-Interface 1".into(),
        mac: [0; 6],
        mtu: u32::MAX,
        speed: 1_073_741_824,
        address: Some((Ipv4Addr::LOCALHOST, 8)),
        gateway: None,
        dns: Vec::new(),
        dhcp: false,
        dhcp_server: None,
        suffix: String::new(),
        up: true,
        received: 0,
        sent: 0,
    });
    list
}

/// The machine's adapters now.
pub fn adapters() -> Vec<Adapter> {
    adapters_of(&netcfg::cards(), &|guid| netcfg::load(guid).suffix)
}

/// IP_ADAPTER_ADDRESSES_LH entries for `adapters` at `base`, each with its
/// unicast address (unless GAA_FLAG_SKIP_UNICAST), name servers (unless
/// GAA_FLAG_SKIP_DNS_SERVER), gateway (with GAA_FLAG_INCLUDE_GATEWAYS) and
/// its strings, in the process's layout (`size`: pointer size).
/// (`base` whole: a 64-bit program's buffer may be above 4 GiB, and the
/// pointers inside it are, #2028.)
pub fn adapter_addresses(adapters: &[Adapter], base: impl Into<u64>, size: u32, flags: u32) -> Vec<u8> {
    let base: u64 = base.into();
    let wide = size == 8;
    let (entry, unicast) = if wide { (448u32, 64u32) } else { (376, 48) };
    // IP_ADAPTER_DNS_SERVER_ADDRESS and IP_ADAPTER_GATEWAY_ADDRESS.
    let listed = if wide { 32u32 } else { 24 };
    let mut out: Vec<u8> = Vec::new();
    let put = |out: &mut Vec<u8>, at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    // (An offset in the entries, as the pointer at `base` it is.)
    let ptr = |offset: u32| -> Vec<u8> { (base + u64::from(offset)).to_le_bytes()[..size as usize].to_vec() };
    // Offsets of the fields, 64-bit then 32-bit.
    let o = |x64: usize, x86: usize| if wide { x64 } else { x86 };
    // A SOCKADDR_IN of `address`, at the end; its offset.
    let sockaddr = |out: &mut Vec<u8>, address: Ipv4Addr| -> u32 {
        let at = (out.len() + 7) & !7;
        out.resize(at + 16, 0);
        out[at..at + 2].copy_from_slice(&2u16.to_le_bytes());
        out[at + 4..at + 8].copy_from_slice(&address.octets());
        at as u32
    };
    let mut previous_next: Option<usize> = None;
    for adapter in adapters {
        let start = (out.len() + 7) & !7;
        out.resize(start + entry as usize, 0);
        let at = |offset: usize| start + offset;
        if let Some(next) = previous_next {
            put(&mut out, next, &ptr(start as u32));
        }
        previous_next = Some(at(o(8, 8)));
        put(&mut out, at(0), &entry.to_le_bytes());
        put(&mut out, at(4), &adapter.index.to_le_bytes());
        put(&mut out, at(o(80, 44)), &adapter.mac);
        put(&mut out, at(o(88, 52)), &(if adapter.loopback() { 0u32 } else { 6 }).to_le_bytes());
        // IP_ADAPTER_IPV4_ENABLED, and IP_ADAPTER_DDNS_ENABLED and
        // IP_ADAPTER_DHCP_ENABLED for a card (DHCP's when it is).
        let adapter_flags: u32 = if adapter.loopback() { 0x80 } else { 0x81 | if adapter.dhcp { 4 } else { 0 } };
        put(&mut out, at(o(92, 56)), &adapter_flags.to_le_bytes());
        put(&mut out, at(o(96, 60)), &adapter.mtu.to_le_bytes());
        put(&mut out, at(o(100, 64)), &adapter.kind.to_le_bytes());
        put(&mut out, at(o(104, 68)), &(if adapter.up { 1u32 } else { 2 }).to_le_bytes()); // IfOperStatusUp, Down
        put(&mut out, at(o(112, 76)), &adapter.index.to_le_bytes()); // ZoneIndices[0]
        put(&mut out, at(o(184, 144)), &adapter.speed.to_le_bytes());
        put(&mut out, at(o(192, 152)), &adapter.speed.to_le_bytes());
        put(&mut out, at(o(216, 168)), &(if adapter.loopback() { 75u32 } else { 25 }).to_le_bytes()); // Ipv4Metric
        put(&mut out, at(o(224, 176)), &adapter.luid().to_le_bytes());
        put(&mut out, at(o(252, 196)), &netcfg::guid_bytes(&adapter.guid)); // NetworkGuid
        put(&mut out, at(o(268, 212)), &1u32.to_le_bytes()); // NET_IF_CONNECTION_DEDICATED
        // The unicast address and its SOCKADDR_IN.
        if let (0, Some((address, prefix))) = (flags & 1, adapter.address) {
            let item = ((out.len() + 7) & !7) as u32;
            out.resize((item + unicast) as usize, 0);
            put(&mut out, at(o(24, 16)), &ptr(item));
            let a = item as usize;
            put(&mut out, a, &unicast.to_le_bytes());
            let socket = sockaddr(&mut out, address);
            put(&mut out, a + o(16, 12), &ptr(socket));
            put(&mut out, a + o(24, 16), &16u32.to_le_bytes());
            // IpPrefixOriginManual 1 / Dhcp 3 (loopback: WellKnown 2),
            // the suffix's likewise, IpDadStatePreferred.
            let origin: u32 = if adapter.loopback() { 2 } else if adapter.dhcp { 3 } else { 1 };
            put(&mut out, a + o(32, 20), &origin.to_le_bytes());
            put(&mut out, a + o(36, 24), &origin.to_le_bytes());
            put(&mut out, a + o(40, 28), &4u32.to_le_bytes());
            for offset in [o(44, 32), o(48, 36), o(52, 40)] {
                put(&mut out, a + offset, &u32::MAX.to_le_bytes()); // infinite lifetimes
            }
            out[a + o(56, 44)] = prefix;
        }
        // A list of addresses (name servers, gateways): linked items.
        let chain = |out: &mut Vec<u8>, field: usize, addresses: &[Ipv4Addr]| {
            let mut link = field;
            for address in addresses {
                let item = ((out.len() + 7) & !7) as u32;
                out.resize((item + listed) as usize, 0);
                put(out, link, &ptr(item));
                let a = item as usize;
                put(out, a, &listed.to_le_bytes());
                let socket = sockaddr(out, *address);
                put(out, a + o(16, 12), &ptr(socket));
                put(out, a + o(24, 16), &16u32.to_le_bytes());
                link = a + 8;
            }
        };
        if flags & 8 == 0 {
            chain(&mut out, at(o(48, 28)), &adapter.dns);
        }
        if flags & 0x80 != 0 {
            chain(&mut out, at(o(208, 164)), &adapter.gateway.into_iter().collect::<Vec<_>>());
        }
        if let Some(server) = adapter.dhcp_server.filter(|_| adapter.dhcp) {
            let socket = sockaddr(&mut out, server);
            put(&mut out, at(o(232, 184)), &ptr(socket));
            put(&mut out, at(o(240, 188)), &16u32.to_le_bytes());
        }
        // The strings: the adapter's name (ANSI), DNS suffix, description and
        // friendly name (UTF-16).
        let text = |out: &mut Vec<u8>, field: usize, bytes: Vec<u8>| {
            let at_text = (out.len() + 1) & !1;
            out.resize(at_text, 0);
            out.extend_from_slice(&bytes);
            put(out, field, &ptr(at_text as u32));
        };
        text(&mut out, at(o(16, 12)), [adapter.guid.as_bytes(), &[0]].concat());
        let utf16 = |t: &str| t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        text(&mut out, at(o(56, 32)), utf16(&adapter.suffix));
        text(&mut out, at(o(64, 36)), utf16(&adapter.description));
        text(&mut out, at(o(72, 40)), utf16(&adapter.friendly));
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
            _ => [crate::win32::unicode::string_to_cp(query).as_slice(), &[0]].concat(),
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

/// The row a change notification's callback gets: the first card's,
/// zeroed but for its family and (an interface's or an address's row)
/// the card's LUID and index. Kept for the registration's life.
fn changed_row(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, family: u32) -> u32 {
    let Some(row) = ctx.shared.borrow_mut().heap.alloc(256) else { return 0 };
    let mut bytes = vec![0u8; 256];
    bytes[..2].copy_from_slice(&(family as u16).to_le_bytes());
    let card = adapters().into_iter().find(|a| !a.loopback());
    if let Some(card) = card {
        // MIB_IPINTERFACE_ROW: Family, InterfaceLuid at 8, InterfaceIndex
        // at 16; MIB_UNICASTIPADDRESS_ROW: Address (a SOCKADDR_INET),
        // InterfaceLuid at 32, InterfaceIndex at 40.
        let at = if name == "NotifyUnicastIpAddressChange" { 32 } else { 8 };
        if name != "NotifyRouteChange2" {
            bytes[at..at + 8].copy_from_slice(&card.luid().to_le_bytes());
            bytes[at + 8..at + 12].copy_from_slice(&card.index.to_le_bytes());
        }
        if let (true, Some((address, _))) = (name == "NotifyUnicastIpAddressChange", card.address) {
            bytes[4..8].copy_from_slice(&address.octets());
        }
    }
    let _ = memory.write_bytes(row, &bytes);
    row
}

const ERROR_IO_PENDING: u64 = 997;
const STATUS_PENDING: u64 = 0x103;
const STATUS_CANCELLED: u64 = 0xC000_0120;
const INFINITE: u32 = u32::MAX;

fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// The threads waiting in NotifyAddrChange without an OVERLAPPED, and
/// the event each waits for (made again when the thread comes back on
/// the CPU).
#[derive(Debug, Default)]
pub struct AddrWaits(std::collections::HashMap<u32, u32>);

/// A NotifyAddrChange's owner for a thread waiting in it.
const WAITING: u64 = 1 << 40;

fn addr_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, overlapped: u64) -> u64 {
    if overlapped != 0 {
        let size = u64::from(memory.ptr_size());
        let event = memory.read_ptr_at(overlapped + 2 * size + 8).unwrap_or(0) as u32;
        let _ = memory.write_ptr_at(overlapped, STATUS_PENDING);
        watch::add(ctx, memory, Topic::Addresses, Target::Event { event, overlapped }, overlapped, false);
        if handle != 0 {
            let _ = memory.write_ptr_at(handle, u64::from(ctx.shared.borrow_mut().stand_in("address change").unwrap_or(0)));
        }
        return ERROR_IO_PENDING;
    }
    let thread = memory.current_thread();
    let known = ctx.shared.borrow().ext.find::<AddrWaits>().and_then(|w| w.0.get(&thread).copied());
    let event = match known {
        Some(event) => event,
        None => {
            let event = win32(ctx, memory, "CreateEventW", &[0, 0, 0, 0]);
            ctx.shared.borrow_mut().ext.get_mut::<AddrWaits>().0.insert(thread, event);
            watch::add(ctx, memory, Topic::Addresses, Target::Event { event, overlapped: 0 }, WAITING | u64::from(thread), false);
            event
        }
    };
    let result = win32(ctx, memory, "WaitForSingleObject", &[event, INFINITE]);
    if ctx.shared.borrow().sync.waits_for_thread(thread) {
        // Off the CPU: made again when the event is set.
        return NO_ERROR;
    }
    ctx.shared.borrow_mut().ext.get_mut::<AddrWaits>().0.remove(&thread);
    watch::remove(ctx, WAITING | u64::from(thread), None);
    win32(ctx, memory, "CloseHandle", &[event]);
    if result == 0 { NO_ERROR } else { ERROR_INVALID_PARAMETER }
}

/// Call registration `handle`'s callback for the initial state (context,
/// no row, MibInitialNotification), unless it was cancelled meanwhile.
fn initial_notification(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) {
    let Some((callback, context)) = ctx.shared.borrow().nt6.ip_changes.get(&handle).copied() else { return };
    let _ = memory.call_guest_at(callback, &[context, 0, INITIAL_NOTIFICATION as u64]);
}

fn free_records(ctx: &ApiContext, memory: &mut dyn GuestMemory, first: u32) {
    let mut record = first;
    for _ in 0..1024 {
        if record == 0 {
            break;
        }
        // (A next record above 4 GiB is none of OTW's: the walk ends.)
        let next = u32::try_from(memory.read_ptr(record).unwrap_or(0)).unwrap_or(0);
        ctx.shared.borrow_mut().heap.free(record);
        record = next;
    }
}

#[cfg(test)]
#[path = "net_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, x64};
    use super::*;

    fn on_network(on: bool) {
        let card = CardStatus {
            driver: "virtio-net".into(),
            mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56],
            link: on,
            address: on.then(|| (Ipv4Addr::new(10, 0, 2, 15), 24)),
            gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
            ..CardStatus::default()
        };
        netcfg::set_test_cards(Some(vec![card]));
    }

    /// DnsQuery asks the name servers without the process's lock (#1706).
    #[test]
    fn a_dns_query_is_asked_without_the_lock() {
        let (ctx, mut memory) = x64();
        let _ = memory.write_bytes(0x100, b"192.0.2.7\0");
        let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "DnsQuery_A");
        assert_eq!(call(&ctx, &mut memory, "DnsQuery_A", &[0x100, 1, 0, 0, 0x200, 0]), 0);
        assert_eq!(crate::win32::slow::take_released(), [true]);
        assert_ne!(memory.read_u64(0x200), Some(0), "a record");
    }

    fn listeners(ctx: &ApiContext) -> Vec<watch::Listener> {
        ctx.shared.borrow().ext.find::<watch::Watch>().map(|w| w.listeners.values().cloned().collect()).unwrap_or_default()
    }

    #[test]
    fn the_connectivity_hint_says_the_level_and_the_cost() {
        // GetNetworkConnectivityHint (#577, #574): InternetAccess (3) and
        // a metered connection's Fixed cost (2); no network: None (1),
        // the cost unknown (0).
        let (ctx, mut memory) = x64();
        on_network(true);
        status::set_metered(true);
        assert_eq!(call(&ctx, &mut memory, "GetNetworkConnectivityHint", &[0x100]), NO_ERROR);
        assert_eq!(memory.read_bytes(0x100, 12).unwrap(), [3, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
        on_network(false);
        call(&ctx, &mut memory, "GetNetworkConnectivityHint", &[0x100]);
        assert_eq!(memory.read_bytes(0x100, 12).unwrap(), [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(call(&ctx, &mut memory, "GetNetworkConnectivityHint", &[0]), ERROR_INVALID_PARAMETER);
        status::set_metered(false);
        assert_eq!((arg_count("GetNetworkConnectivityHint"), arg_count("NotifyNetworkConnectivityHintChange")), (Some(1), Some(4)));
    }

    #[test]
    fn a_hint_change_registration_is_a_listener_until_cancelled() {
        let (ctx, mut memory) = x64();
        on_network(true);
        // (callback, context, InitialNotification TRUE, &handle)
        assert_eq!(call(&ctx, &mut memory, "NotifyNetworkConnectivityHintChange", &[0x5000, 0x77, 1, 0x200]), NO_ERROR);
        let handle = memory.read_u64(0x200).unwrap();
        let heard = listeners(&ctx);
        assert_eq!(heard.len(), 1);
        assert_eq!(heard[0].topic, Topic::Hint);
        assert!(matches!(heard[0].target, Target::Hint { callback: 0x5000, context: 0x77, copy } if copy != 0));
        assert_eq!(heard[0].seen, "(initial)", "told at once of how it is");
        assert_eq!(call(&ctx, &mut memory, "NotifyNetworkConnectivityHintChange", &[0, 0x77, 0, 0x200]), ERROR_INVALID_PARAMETER);
        assert_eq!(call(&ctx, &mut memory, "CancelMibChangeNotify2", &[handle]), NO_ERROR);
        assert!(listeners(&ctx).is_empty());
        assert_eq!(call(&ctx, &mut memory, "CancelMibChangeNotify2", &[handle]), ERROR_INVALID_HANDLE);
    }

    #[test]
    fn notify_addr_change_with_an_overlapped_waits_for_the_next_change() {
        // (&handle, overlapped): ERROR_IO_PENDING, its event set at the
        // next change of address; CancelIPChangeNotify completes it as
        // cancelled.
        let (ctx, mut memory) = x64();
        on_network(true);
        let overlapped = 0x300;
        let _ = memory.write_u64(overlapped + 24, 0x20c);
        assert_eq!(call(&ctx, &mut memory, "NotifyAddrChange", &[0x400, overlapped as u64]), ERROR_IO_PENDING);
        assert_eq!(memory.read_u64(overlapped), Some(STATUS_PENDING));
        assert_ne!(memory.read_u64(0x400), Some(0));
        let heard = listeners(&ctx);
        assert_eq!((heard.len(), heard[0].topic), (1, Topic::Addresses));
        assert_eq!(heard[0].target, Target::Event { event: 0x20c, overlapped: overlapped as u64 });
        assert_eq!(call(&ctx, &mut memory, "CancelIPChangeNotify", &[overlapped as u64]), 1);
        assert_eq!(memory.read_u64(overlapped), Some(STATUS_CANCELLED));
        assert!(listeners(&ctx).is_empty());
        assert_eq!(call(&ctx, &mut memory, "CancelIPChangeNotify", &[overlapped as u64]), 0);
    }

    #[test]
    fn an_interface_change_registration_hears_of_later_changes_with_a_row() {
        // Firefox's OnInterfaceChange (#577): after the initial
        // notification, a cable out or in calls it again (context, the
        // first card's row, MibParameterNotification), and Firefox checks
        // its link.
        let (ctx, mut memory) = x64();
        on_network(true);
        assert_eq!(call(&ctx, &mut memory, "NotifyIpInterfaceChange", &[AF_INET as u64, 0x5000, 0x77, 0, 0x100]), NO_ERROR);
        let heard = listeners(&ctx);
        assert_eq!(heard[0].topic, Topic::Addresses);
        let Target::Call { function, args } = &heard[0].target else { panic!("{heard:?}") };
        assert_eq!((*function, args[0], args[2]), (0x5000, 0x77, u64::from(PARAMETER_NOTIFICATION)));
        let row = args[1] as u32;
        let card = adapters().into_iter().find(|a| !a.loopback()).unwrap();
        assert_eq!(memory.read_bytes(row, 2).unwrap(), (AF_INET as u16).to_le_bytes());
        assert_eq!(memory.read_u64(row + 8), Some(card.luid()));
        assert_eq!(memory.read_u32(row + 16), Some(card.index));
        let handle = memory.read_u64(0x100).unwrap();
        assert_eq!(call(&ctx, &mut memory, "CancelMibChangeNotify2", &[handle]), NO_ERROR);
        assert!(listeners(&ctx).is_empty());
    }

    #[test]
    fn wininet_is_online_only_with_the_internet() {
        // InternetGetConnectedState (#577): online as the internet check
        // says; on a network without the internet, FALSE but a LAN
        // connection; with no network, offline.
        let (ctx, mut memory) = x64();
        on_network(true);
        assert_eq!(call(&ctx, &mut memory, "InternetGetConnectedState", &[0x100, 0]), 1);
        assert_eq!(memory.read_u32(0x100), Some(2));
        on_network(false);
        assert_eq!(call(&ctx, &mut memory, "InternetGetConnectedState", &[0x100, 0]), 0);
        assert_eq!(memory.read_u32(0x100), Some(0x20));
    }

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

    /// A process whose calls into its code, new threads and changes of
    /// where a thread goes on are noted rather than made. `stack`: where
    /// a new thread's stack pointer is (None: the runner cannot say).
    struct Noting {
        memory: super::super::testing::Sparse,
        calls: Vec<(u32, Vec<u64>)>,
        threads: Vec<(u32, u32)>,
        wide: bool,
        stack: Option<u32>,
        resumed: Option<crate::win32::Resume>,
        resumed_full: Option<crate::kernel::memory::FullRegisters>,
    }
    impl Noting {
        fn new(wide: bool, stack: Option<u32>) -> Self {
            let memory = super::super::testing::Sparse::new(if wide { 8 } else { 4 });
            Self { memory, calls: Vec::new(), threads: Vec::new(), wide, stack, resumed: None, resumed_full: None }
        }
    }
    impl GuestMemory for Noting {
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
            if self.wide { 8 } else { 4 }
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.calls.push((func, args.to_vec()));
            Some(0)
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            self.calls.push((func, args.iter().map(|&a| u64::from(a)).collect()));
            Some(0)
        }
        fn create_thread(&mut self, entry: u32, param: u32, _stack_size: u32) -> Option<u32> {
            self.threads.push((entry, param));
            Some(7)
        }
        fn registers(&mut self) -> Option<crate::kernel::memory::Registers> {
            let esp = self.stack?;
            Some(crate::kernel::memory::Registers { eax: 0, ebx: 0, ecx: 0, edx: 0, esi: 0, edi: 0, ebp: 0, esp })
        }
        fn full_registers(&mut self) -> Option<crate::kernel::memory::FullRegisters> {
            let rsp = self.stack?;
            let mut full = crate::kernel::memory::FullRegisters::default();
            full.gpr[4] = u64::from(rsp) - 0x28; // the entry thunk's own frame
            full.gpr[5] = 0x1234;
            Some(full)
        }
        fn request_resume(&mut self, resume: crate::win32::Resume) {
            self.resumed = Some(resume);
        }
        fn request_resume_full(&mut self, registers: crate::kernel::memory::FullRegisters) {
            self.resumed_full = Some(registers);
        }
    }

    fn builtin(ctx: &mut ApiContext) {
        ctx.builtin = std::rc::Rc::new([("OTW_IpChangeCallbacks".to_string(), 0x7000_0400)].into_iter().collect());
    }

    fn noted(ctx: &ApiContext, memory: &mut Noting, name: &str, args: &[u64]) -> u64 {
        super::super::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
    }

    #[test]
    fn the_initial_change_notification_comes_on_a_thread_of_its_own() {
        // #225: Firefox registers with InitialNotification TRUE. Its
        // callback, made inside the call, waited for a lock Firefox's first
        // thread held under it. It is made on a new thread instead.
        let (mut ctx, _) = x64();
        builtin(&mut ctx);
        let mut memory = Noting::new(true, Some(0x6ad0_ff38));
        assert_eq!(noted(&ctx, &mut memory, "NotifyIpInterfaceChange", &[AF_UNSPEC as u64, 0x5000, 0x77, 1, 0x100]), NO_ERROR);
        let handle = memory.read_u64(0x100).unwrap() as u32;
        assert!(memory.calls.is_empty(), "not inside the call: {:x?}", memory.calls);
        assert_eq!(memory.threads, vec![(0x7000_0400, handle)]);
        // Cancelled before its thread ran: nothing, the thread just ends.
        assert_eq!(noted(&ctx, &mut memory, "NotifyRouteChange2", &[AF_INET as u64, 0x6000, 0x88, 1, 0x100]), NO_ERROR);
        let second = memory.read_u64(0x100).unwrap();
        assert_eq!(noted(&ctx, &mut memory, "CancelMibChangeNotify2", &[second]), NO_ERROR);
        assert_eq!(noted(&ctx, &mut memory, "OTW_IpChangeCallbacks", &[second]), 0);
        assert!(memory.calls.is_empty() && memory.resumed_full.is_none());
        // Without the initial notification, no thread.
        assert_eq!(noted(&ctx, &mut memory, "NotifyIpInterfaceChange", &[AF_UNSPEC as u64, 0x5000, 0x77, 0, 0x100]), NO_ERROR);
        assert_eq!(memory.threads.len(), 2);
    }

    #[test]
    fn the_callback_thread_runs_the_callback_as_its_own_code() {
        // #231: the thread made the callback from inside its start
        // routine, a call into the program from OTW's code. A thread at
        // such a callback level cannot come off the CPU: when Firefox's
        // callback waited for a lock its first thread held (that thread
        // under it, letting others run), neither went on. The thread goes
        // on in the callback instead, with nothing of OTW's under it:
        // (context, no row, MibInitialNotification) in RCX, RDX, R8, and
        // the thread's end as its return address.
        let (mut ctx, _) = x64();
        builtin(&mut ctx);
        let mut memory = Noting::new(true, Some(0x6ad0_ff38));
        let _ = memory.write_u64(0x6ad0_ff38, 0x7000_0010); // the thread's end
        assert_eq!(noted(&ctx, &mut memory, "NotifyIpInterfaceChange", &[AF_UNSPEC as u64, 0x6316_fe20, 0x4923_4970, 1, 0x100]), NO_ERROR);
        let handle = memory.read_u64(0x100).unwrap();
        assert_eq!(noted(&ctx, &mut memory, "OTW_IpChangeCallbacks", &[handle]), 0);
        assert!(memory.calls.is_empty(), "no call into the program: {:x?}", memory.calls);
        let full = memory.resumed_full.clone().expect("the thread goes on in the callback");
        assert_eq!(full.rip, 0x6316_fe20);
        assert_eq!((full.gpr[1], full.gpr[2], full.gpr[8]), (0x4923_4970, 0, u64::from(INITIAL_NOTIFICATION)));
        assert_eq!(memory.read_u64(full.gpr[4] as u32), Some(0x7000_0010), "returns where the thread ends");
        assert_eq!(full.gpr[4] % 16, 8);
        assert_eq!(full.gpr[5], 0);
    }

    #[test]
    fn a_32_bit_callback_thread_finds_its_arguments_on_the_stack() {
        // stdcall: above the return address the new thread starts with.
        let (mut ctx, _) = super::super::testing::x86();
        builtin(&mut ctx);
        let mut memory = Noting::new(false, Some(0x1000_fff0));
        let _ = memory.write_u32(0x1000_fff0, 0x7000_0010); // the thread's end
        assert_eq!(noted(&ctx, &mut memory, "NotifyIpInterfaceChange", &[AF_INET as u64, 0x5000, 0x77, 1, 0x100]), NO_ERROR);
        let handle = memory.read_u32(0x100).unwrap();
        assert_eq!(noted(&ctx, &mut memory, "OTW_IpChangeCallbacks", &[u64::from(handle)]), 0);
        assert!(memory.calls.is_empty());
        let resume = memory.resumed.expect("the thread goes on in the callback");
        assert_eq!((resume.eip, resume.ebp), (0x5000, 0));
        assert_eq!(memory.read_u32(resume.esp), Some(0x7000_0010), "returns where the thread ends");
        let args: Vec<u32> = (0..3).map(|i| memory.read_u32(resume.esp + 4 + 4 * i).unwrap()).collect();
        assert_eq!(args, [0x77, 0, INITIAL_NOTIFICATION]);
    }

    #[test]
    fn the_initial_change_notification_is_made_in_the_call_where_no_thread_can_start() {
        // A runner that cannot start threads: made at once, as before.
        let (ctx, _) = x64();
        let mut memory = Noting::new(true, None);
        assert_eq!(noted(&ctx, &mut memory, "NotifyIpInterfaceChange", &[AF_UNSPEC as u64, 0x5000, 0x77, 1, 0x100]), NO_ERROR);
        assert_eq!(memory.calls, vec![(0x5000, vec![0x77, 0, INITIAL_NOTIFICATION as u64])]);
        // ... and one that cannot say where its new thread is: made by it.
        let (mut ctx, _) = x64();
        builtin(&mut ctx);
        let mut memory = Noting::new(true, None);
        assert_eq!(noted(&ctx, &mut memory, "NotifyIpInterfaceChange", &[AF_UNSPEC as u64, 0x5000, 0x77, 1, 0x100]), NO_ERROR);
        let handle = memory.read_u64(0x100).unwrap();
        assert_eq!(noted(&ctx, &mut memory, "OTW_IpChangeCallbacks", &[handle]), 0);
        assert_eq!(memory.calls, vec![(0x5000, vec![0x77, 0, INITIAL_NOTIFICATION as u64])]);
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

    fn qemu() -> CardStatus {
        CardStatus {
            driver: "virtio-net".into(),
            mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56],
            link: true,
            dhcp: true,
            address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)),
            gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
            dns: vec![Ipv4Addr::new(10, 0, 2, 3), Ipv4Addr::new(1, 1, 1, 1)],
            dhcp_server: Some(Ipv4Addr::new(10, 0, 2, 2)),
            ..CardStatus::default()
        }
    }

    #[test]
    fn adapters_are_linked_with_their_addresses() {
        let list = adapters_of(&[qemu()], &|_| "lan".into());
        assert_eq!(list.len(), 2);
        let base = 0x10_0000u32;
        let bytes = adapter_addresses(&list, base, 8, 0x80);
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        let at = |va: u64| (va - base as u64) as usize;
        assert_eq!(u32_at(0), 448);
        assert_eq!(u32_at(4), FIRST_CARD);
        assert_eq!(u32_at(100), 6); // Ethernet
        assert_eq!(u32_at(104), 1); // up
        assert_eq!(u32_at(92) & 4, 4, "DHCP");
        let second = at(u64_at(8));
        assert_eq!(u32_at(second + 100), 24); // the loopback adapter
        assert_eq!(u64_at(second + 8), 0);
        let unicast = at(u64_at(24));
        let sockaddr = at(u64_at(unicast + 16));
        assert_eq!(&bytes[sockaddr..sockaddr + 8], &[2, 0, 0, 0, 10, 0, 2, 15]);
        assert_eq!(bytes[unicast + 56], 24);
        // The name servers, in order, then the gateway.
        let first = at(u64_at(48));
        assert_eq!(&bytes[at(u64_at(first + 16)) + 4..at(u64_at(first + 16)) + 8], &[10, 0, 2, 3]);
        let next = at(u64_at(first + 8));
        assert_eq!(&bytes[at(u64_at(next + 16)) + 4..at(u64_at(next + 16)) + 8], &[1, 1, 1, 1]);
        assert_eq!(u64_at(next + 8), 0);
        let gateway = at(u64_at(208));
        assert_eq!(&bytes[at(u64_at(gateway + 16)) + 4..at(u64_at(gateway + 16)) + 8], &[10, 0, 2, 2]);
        assert_eq!(&bytes[at(u64_at(232)) + 4..at(u64_at(232)) + 8], &[10, 0, 2, 2], "the DHCP server");
        let friendly = at(u64_at(72));
        assert_eq!(&bytes[friendly..friendly + 4], &[b'E', 0, b't', 0]);
        let suffix = at(u64_at(56));
        assert_eq!(&bytes[suffix..suffix + 6], &[b'l', 0, b'a', 0, b'n', 0]);
        assert_eq!(&bytes[252..256], &[0x2D, 0x57, 0x54, 0x4F], "the network GUID");
        // Without gateways unless asked, without name servers or unicast
        // addresses when told to skip them.
        let plain = adapter_addresses(&list, base, 8, 1 | 8);
        assert_eq!(u64::from_le_bytes(plain[24..32].try_into().unwrap()), 0);
        assert_eq!(u64::from_le_bytes(plain[48..56].try_into().unwrap()), 0);
        assert_eq!(u64::from_le_bytes(plain[208..216].try_into().unwrap()), 0);
        // A card set by hand: no DHCP flag; a card without a link: down.
        let fixed = adapters_of(&[CardStatus { dhcp: false, link: false, ..qemu() }], &|_| String::new());
        let bytes = adapter_addresses(&fixed, base, 8, 0);
        assert_eq!(u32::from_le_bytes(bytes[92..96].try_into().unwrap()) & 4, 0);
        assert_eq!(u32::from_le_bytes(bytes[104..108].try_into().unwrap()), 2);
        // Without a card, only the loopback adapter; the 32-bit layout.
        assert_eq!(adapters_of(&[], &|_| String::new()).len(), 1);
        let small = adapter_addresses(&list, base, 4, 0);
        assert_eq!(u32::from_le_bytes(small[0..4].try_into().unwrap()), 376);
        let first = u32::from_le_bytes(small[28..32].try_into().unwrap()) - base;
        assert_eq!(u32::from_le_bytes(small[first as usize..first as usize + 4].try_into().unwrap()), 24);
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

    /// NotifyAddrChange and CancelIPChangeNotify of an OVERLAPPED above
    /// 4 GiB whose low half is 0 (the 64-bit MSYS2 runtime's heap, #2024):
    /// its status, its event and the handle out are read and written at
    /// the whole address, and the listener is the whole OVERLAPPED's.
    #[test]
    fn notify_addr_change_of_an_overlapped_above_4_gib_is_whole() {
        use super::super::testing::High;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut memory = High::new();
        on_network(true);
        let (overlapped, handle) = (0x8_0000_0000u64, 0x8_0000_0100u64);
        let event = win32(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]);
        let _ = memory.write_bytes_at(overlapped, &[0; 32]);
        let _ = memory.write_bytes_at(overlapped + 24, &u64::from(event).to_le_bytes());
        assert_eq!(super::call(&ctx, &mut memory, "NotifyAddrChange", &[handle, overlapped]), Some(ERROR_IO_PENDING));
        assert_eq!(memory.read_u64_at(overlapped), Some(STATUS_PENDING));
        assert_ne!(memory.read_u64_at(handle), Some(0), "the handle, written whole");
        let heard = listeners(&ctx);
        assert_eq!(heard.len(), 1);
        assert_eq!(heard[0].target, Target::Event { event, overlapped });
        assert_eq!(win32(&ctx, &mut memory, "WaitForSingleObject", &[event, 0]), 0x102, "not set yet");
        assert_eq!(super::call(&ctx, &mut memory, "CancelIPChangeNotify", &[overlapped]), Some(1));
        assert_eq!(memory.read_u64_at(overlapped), Some(STATUS_CANCELLED));
        assert_eq!(win32(&ctx, &mut memory, "WaitForSingleObject", &[event, 0]), 0, "the event of the whole OVERLAPPED set");
        assert!(listeners(&ctx).is_empty());
        assert_eq!(super::call(&ctx, &mut memory, "CancelIPChangeNotify", &[overlapped]), Some(0));
        assert!((0..0x1_0000u32).all(|at| !memory.low.memory.0.contains_key(&at)), "nothing in the low 64 KiB");
    }

    #[test]
    fn a_change_callback_above_4_gib_is_called_at_its_whole_address() {
        // #271: the initial notification called the low 32 bits of it.
        use super::super::testing::{Calls, HIGH};
        let (ctx, sparse) = x64();
        let mut memory = Calls::new(sparse);
        assert_eq!(super::call(&ctx, &mut memory, "NotifyIpInterfaceChange", &[0, HIGH, 0x1_0000_0042, 1, 0x500]), Some(NO_ERROR));
        assert_eq!(memory.calls, vec![(HIGH, vec![0x1_0000_0042, 0, INITIAL_NOTIFICATION as u64])]);
    }
}
