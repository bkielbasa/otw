//! IP Helper's other views of the same adapters (`net::adapters`), so
//! that every function a program asks agrees: GetAdaptersInfo,
//! GetNetworkParams, GetIfTable2 and GetIfEntry2, GetIpAddrTable, the
//! interface identifiers' conversions (ConvertInterface*), and DNSAPI's
//! DnsFlushResolverCache.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

use super::net::{adapters, Adapter};
use crate::win32::netcfg;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const NO_ERROR: u64 = 0;
const ERROR_FILE_NOT_FOUND: u64 = 2;
const ERROR_NOT_ENOUGH_MEMORY: u64 = 8;
const ERROR_INVALID_PARAMETER: u64 = 87;
const ERROR_INSUFFICIENT_BUFFER: u64 = 122;
const ERROR_BUFFER_OVERFLOW: u64 = 111;
const ERROR_NO_DATA: u64 = 232;

/// MIB_IF_ROW2's size (the same for 32- and 64-bit processes).
pub const IF_ROW2: usize = 1352;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DnsFlushResolverCache" => 0,
        "GetIfTable2" | "GetIfEntry2" | "FreeMibTable" | "GetNumberOfInterfaces" | "if_nametoindex" => 1,
        "GetAdaptersInfo" | "GetNetworkParams" | "GetIfTable2Ex" | "ConvertInterfaceLuidToIndex" | "ConvertInterfaceIndexToLuid"
        | "ConvertInterfaceLuidToGuid" | "ConvertInterfaceGuidToLuid" | "ConvertInterfaceNameToLuidW"
        | "ConvertInterfaceNameToLuidA" | "ConvertInterfaceAliasToLuid" | "if_indextoname" | "GetBestInterface"
        | "GetBestInterfaceEx" => 2,
        "ConvertInterfaceLuidToNameW" | "ConvertInterfaceLuidToNameA" | "ConvertInterfaceLuidToAlias" | "GetIpAddrTable" => 3,
        _ => return super::ipif::arg_count(name),
    })
}

/// A fixed-size ANSI field.
fn fixed(text: &str, size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size];
    let bytes = text.as_bytes();
    let n = bytes.len().min(size - 1);
    out[..n].copy_from_slice(&bytes[..n]);
    out
}

fn put(out: &mut [u8], at: usize, bytes: &[u8]) {
    out[at..at + bytes.len()].copy_from_slice(bytes);
}

/// IP_ADDR_STRING's size: Next, IpAddress[16], IpMask[16], Context.
fn addr_string_size(size: u32) -> usize {
    if size == 8 { 48 } else { 40 }
}

/// An IP_ADDR_STRING at `at` (its Next left as it is).
fn addr_string(out: &mut [u8], at: usize, size: u32, address: &str, mask: &str, context: u32) {
    let p = size as usize;
    put(out, at + p, &fixed(address, 16));
    put(out, at + p + 16, &fixed(mask, 16));
    put(out, at + p + 32, &context.to_le_bytes());
}

fn ptr(size: u32, value: u64) -> Vec<u8> {
    value.to_le_bytes()[..size as usize].to_vec()
}

/// IP_ADAPTER_INFO entries for the cards (not the loopback adapter) at
/// `base`, linked, in the process's layout. (`base` whole: a 64-bit
/// program's buffer above 4 GiB gets its Next pointers whole, #2028.)
pub fn adapter_info(adapters: &[Adapter], base: u64, size: u32) -> Vec<u8> {
    let wide = size == 8;
    let entry = if wide { 704 } else { 648 };
    let o = |x64: usize, x86: usize| if wide { x64 } else { x86 };
    let cards: Vec<&Adapter> = adapters.iter().filter(|a| !a.loopback()).collect();
    let mut out = vec![0u8; entry * cards.len()];
    for (i, adapter) in cards.iter().enumerate() {
        let at = i * entry;
        if i + 1 < cards.len() {
            put(&mut out, at, &ptr(size, base + (at + entry) as u64));
        }
        put(&mut out, at + o(8, 4), &adapter.index.to_le_bytes()); // ComboIndex
        put(&mut out, at + o(12, 8), &fixed(&adapter.guid, 260));
        put(&mut out, at + o(272, 268), &fixed(&adapter.description, 132));
        put(&mut out, at + o(404, 400), &6u32.to_le_bytes());
        put(&mut out, at + o(408, 404), &adapter.mac);
        put(&mut out, at + o(416, 412), &adapter.index.to_le_bytes());
        put(&mut out, at + o(420, 416), &6u32.to_le_bytes()); // MIB_IF_TYPE_ETHERNET
        put(&mut out, at + o(424, 420), &u32::from(adapter.dhcp).to_le_bytes());
        let (address, mask) = adapter.address.map_or(("0.0.0.0".to_string(), "0.0.0.0".to_string()), |(a, p)| (a.to_string(), netcfg::mask(p).to_string()));
        addr_string(&mut out, at + o(440, 428), size, &address, &mask, adapter.index);
        let gateway = adapter.gateway.map_or("0.0.0.0".to_string(), |g| g.to_string());
        addr_string(&mut out, at + o(488, 468), size, &gateway, "255.255.255.255", 0);
        let server = adapter.dhcp_server.filter(|_| adapter.dhcp).map_or(String::new(), |s| s.to_string());
        addr_string(&mut out, at + o(536, 508), size, &server, "255.255.255.255", 0);
        // No WINS servers; the lease's times unknown (0).
        addr_string(&mut out, at + o(592, 552), size, "", "", 0);
        addr_string(&mut out, at + o(640, 592), size, "", "", 0);
    }
    out
}

/// FIXED_INFO and its further name servers (IP_ADDR_STRINGs after it).
pub fn network_params(host: &str, domain: &str, servers: &[Ipv4Addr], base: u64, size: u32) -> Vec<u8> {
    let wide = size == 8;
    let o = |x64: usize, x86: usize| if wide { x64 } else { x86 };
    let fixed_size = if wide { 600 } else { 584 };
    let item = addr_string_size(size);
    let mut out = vec![0u8; fixed_size + item * servers.len().saturating_sub(1)];
    put(&mut out, 0, &fixed(host, 132));
    put(&mut out, 132, &fixed(domain, 132));
    let list = o(272, 268);
    put(&mut out, o(264, 264), &ptr(size, if servers.is_empty() { 0 } else { base + list as u64 }));
    let mut link = list;
    for (i, server) in servers.iter().enumerate() {
        let at = if i == 0 { list } else { fixed_size + item * (i - 1) };
        if i > 0 {
            put(&mut out, link, &ptr(size, base + at as u64));
        }
        addr_string(&mut out, at, size, &server.to_string(), "", 0);
        link = at;
    }
    put(&mut out, o(320, 308), &1u32.to_le_bytes()); // NodeType: broadcast
    out
}

/// A MIB_IF_ROW2 of an adapter.
pub fn if_row(adapter: &Adapter) -> Vec<u8> {
    let mut row = vec![0u8; IF_ROW2];
    let wide = |text: &str| text.encode_utf16().take(256).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    put(&mut row, 0, &adapter.luid().to_le_bytes());
    put(&mut row, 8, &adapter.index.to_le_bytes());
    put(&mut row, 12, &netcfg::guid_bytes(&adapter.guid));
    put(&mut row, 28, &wide(&adapter.friendly));
    put(&mut row, 542, &wide(&adapter.description));
    let card = !adapter.loopback();
    put(&mut row, 1056, &(if card { 6u32 } else { 0 }).to_le_bytes());
    put(&mut row, 1060, &adapter.mac);
    put(&mut row, 1092, &adapter.mac);
    put(&mut row, 1124, &adapter.mtu.to_le_bytes());
    put(&mut row, 1128, &adapter.kind.to_le_bytes());
    // NdisMedium802_3 0 / NdisMediumLoopback 13; NdisPhysicalMedium802_3 14;
    // NET_IF_ACCESS_BROADCAST 2 / _LOOPBACK 1.
    put(&mut row, 1136, &(if card { 0u32 } else { 13 }).to_le_bytes());
    put(&mut row, 1140, &(if card { 14u32 } else { 0 }).to_le_bytes());
    put(&mut row, 1144, &(if card { 2u32 } else { 1 }).to_le_bytes());
    // HardwareInterface and ConnectorPresent, for a card.
    row[1152] = if card { 0b101 } else { 0 };
    put(&mut row, 1156, &(if adapter.up { 1u32 } else { 2 }).to_le_bytes()); // OperStatus
    put(&mut row, 1160, &1u32.to_le_bytes()); // AdminStatus up
    put(&mut row, 1164, &(if adapter.up { 1u32 } else { 2 }).to_le_bytes()); // MediaConnectState
    put(&mut row, 1168, &netcfg::guid_bytes(&adapter.guid));
    put(&mut row, 1184, &1u32.to_le_bytes()); // NET_IF_CONNECTION_DEDICATED
    put(&mut row, 1192, &adapter.speed.to_le_bytes());
    put(&mut row, 1200, &adapter.speed.to_le_bytes());
    // Frames as unicast packets; their octets as if of a typical size.
    put(&mut row, 1216, &adapter.received.to_le_bytes());
    put(&mut row, 1208, &(adapter.received * 600).to_le_bytes());
    put(&mut row, 1256, &(adapter.received * 600).to_le_bytes());
    put(&mut row, 1288, &adapter.sent.to_le_bytes());
    put(&mut row, 1280, &(adapter.sent * 600).to_le_bytes());
    put(&mut row, 1320, &(adapter.sent * 600).to_le_bytes());
    row
}

/// MIB_IPADDRTABLE: the count, then each address's row.
pub fn ip_addr_table(adapters: &[Adapter]) -> Vec<u8> {
    let rows: Vec<&Adapter> = adapters.iter().filter(|a| a.address.is_some()).collect();
    let mut out = vec![0u8; 4 + 24 * rows.len()];
    put(&mut out, 0, &(rows.len() as u32).to_le_bytes());
    for (i, adapter) in rows.iter().enumerate() {
        let (address, prefix) = adapter.address.expect("filtered");
        let at = 4 + i * 24;
        put(&mut out, at, &address.octets());
        put(&mut out, at + 4, &adapter.index.to_le_bytes());
        put(&mut out, at + 8, &netcfg::mask(prefix).octets());
        put(&mut out, at + 12, &1u32.to_le_bytes()); // BCastAddr
        put(&mut out, at + 16, &65535u32.to_le_bytes()); // ReasmSize
        put(&mut out, at + 22, &1u16.to_le_bytes()); // MIB_IPADDR_PRIMARY
    }
    out
}

fn by_luid(list: &[Adapter], luid: u64) -> Option<&Adapter> {
    list.iter().find(|a| a.luid() == luid)
}

fn read_text(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> String {
    super::read_text_at(memory, va, wide)
}

/// Write `text` to a buffer of `room` characters: ERROR_NOT_ENOUGH_MEMORY
/// when it does not fit with its terminator.
fn give_text(memory: &mut dyn GuestMemory, va: u64, room: u64, text: &str, wide: bool) -> u64 {
    if va == 0 {
        return ERROR_INVALID_PARAMETER;
    }
    if room <= super::text_units(text, wide) as u64 {
        return ERROR_NOT_ENOUGH_MEMORY;
    }
    super::write_text_at(memory, va, text, wide);
    NO_ERROR
}

/// Copy `bytes` into a buffer the caller sized (`&size`), or say how much
/// is needed.
fn fill(memory: &mut dyn GuestMemory, buffer: u64, size_ptr: u64, bytes: &[u8]) -> u64 {
    let room = memory.read_u32_at(size_ptr).unwrap_or(0) as usize;
    if buffer == 0 || room < bytes.len() {
        let _ = memory.write_u32_at(size_ptr, bytes.len() as u32);
        return ERROR_BUFFER_OVERFLOW;
    }
    let _ = memory.write_bytes_at(buffer, bytes);
    NO_ERROR
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    // (Values and handles by `p`; a 64-bit program's pointers whole, `a`.)
    let p = |i: usize| a[i] as u32;
    let size = memory.ptr_size();
    Some(match name {
        "DnsFlushResolverCache" => {
            netcfg::resolver::flush();
            1
        }
        // (buffer, &size)
        "GetAdaptersInfo" => {
            if a[1] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let list = adapters();
            if list.iter().all(Adapter::loopback) {
                return Some(ERROR_NO_DATA);
            }
            let bytes = adapter_info(&list, a[0], size);
            fill(memory, a[0], a[1], &bytes)
        }
        "GetNetworkParams" => {
            if a[1] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let servers = adapters().into_iter().flat_map(|a| a.dns).fold(Vec::new(), |mut all, s| {
                if !all.contains(&s) {
                    all.push(s);
                }
                all
            });
            let bytes = network_params(&netcfg::host_name(), &netcfg::dns_suffix(), &servers, a[0], size);
            fill(memory, a[0], a[1], &bytes)
        }
        // (&table) or (level, &table): a MIB_IF_TABLE2 the caller frees.
        "GetIfTable2" | "GetIfTable2Ex" => {
            let out = if name == "GetIfTable2" { a[0] } else { a[1] };
            if out == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let list = adapters();
            let mut table = vec![0u8; 8];
            put(&mut table, 0, &(list.len() as u32).to_le_bytes());
            for adapter in &list {
                table.extend(if_row(adapter));
            }
            let va = super::alloc(ctx, table.len() as u32);
            if va == 0 {
                return Some(ERROR_NOT_ENOUGH_MEMORY);
            }
            let _ = memory.write_bytes(va, &table);
            let _ = memory.write_ptr_at(out, u64::from(va));
            NO_ERROR
        }
        // (table): one of OTW's (below 4 GiB) freed. A pointer above is
        // none of its, though its low half may be one, which stays (OTW's
        // choice: Windows documents only its own tables, #2028).
        "FreeMibTable" => {
            if let Some(table) = u32::try_from(a[0]).ok().filter(|&t| t != 0) {
                ctx.shared.borrow_mut().heap.free(table);
            }
            NO_ERROR
        }
        // (&row): by its LUID, else its index.
        "GetIfEntry2" => {
            if a[0] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let luid = memory.read_u64_at(a[0]).unwrap_or(0);
            let index = memory.read_u32_at(a[0] + 8).unwrap_or(0);
            let list = adapters();
            let found = if luid != 0 { by_luid(&list, luid) } else { list.iter().find(|a| a.index == index) };
            let Some(adapter) = found else {
                return Some(ERROR_FILE_NOT_FOUND);
            };
            let _ = memory.write_bytes_at(a[0], &if_row(adapter));
            NO_ERROR
        }
        "GetNumberOfInterfaces" => {
            if a[0] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let _ = memory.write_u32_at(a[0], adapters().len() as u32);
            NO_ERROR
        }
        // (table, &size, sorted)
        "GetIpAddrTable" => {
            if a[1] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let bytes = ip_addr_table(&adapters());
            let room = memory.read_u32_at(a[1]).unwrap_or(0) as usize;
            if a[0] == 0 || room < bytes.len() {
                let _ = memory.write_u32_at(a[1], bytes.len() as u32);
                return Some(ERROR_INSUFFICIENT_BUFFER);
            }
            let _ = memory.write_bytes_at(a[0], &bytes);
            NO_ERROR
        }
        // (&luid, &index) and the like: NET_LUID, NET_IFINDEX, GUID.
        "ConvertInterfaceLuidToIndex" | "ConvertInterfaceLuidToGuid" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let list = adapters();
            let Some(adapter) = by_luid(&list, memory.read_u64_at(a[0]).unwrap_or(0)) else {
                return Some(ERROR_FILE_NOT_FOUND);
            };
            if name.ends_with("Index") {
                let _ = memory.write_u32_at(a[1], adapter.index);
            } else {
                let _ = memory.write_bytes_at(a[1], &netcfg::guid_bytes(&adapter.guid));
            }
            NO_ERROR
        }
        "ConvertInterfaceIndexToLuid" | "ConvertInterfaceGuidToLuid" | "ConvertInterfaceNameToLuidW" | "ConvertInterfaceNameToLuidA"
        | "ConvertInterfaceAliasToLuid" => {
            if a[1] == 0 || (name != "ConvertInterfaceIndexToLuid" && a[0] == 0) {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let list = adapters();
            let found = match name {
                "ConvertInterfaceIndexToLuid" => list.iter().find(|a| a.index == p(0)),
                "ConvertInterfaceGuidToLuid" => {
                    let guid = memory.read_bytes_at(a[0], 16).unwrap_or_default();
                    list.iter().find(|a| netcfg::guid_bytes(&a.guid).as_slice() == guid.as_slice())
                }
                _ => {
                    let text = read_text(memory, a[0], name != "ConvertInterfaceNameToLuidA");
                    let alias = name == "ConvertInterfaceAliasToLuid";
                    list.iter().find(|a| if alias { a.friendly.eq_ignore_ascii_case(&text) } else { a.name().eq_ignore_ascii_case(&text) })
                }
            };
            let _ = memory.write_u64_at(a[1], found.map_or(0, Adapter::luid));
            if found.is_none() {
                return Some(if name == "ConvertInterfaceIndexToLuid" { ERROR_FILE_NOT_FOUND } else { ERROR_INVALID_PARAMETER });
            }
            NO_ERROR
        }
        // (&luid, buffer, characters)
        "ConvertInterfaceLuidToNameW" | "ConvertInterfaceLuidToNameA" | "ConvertInterfaceLuidToAlias" => {
            if a[0] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let list = adapters();
            let Some(adapter) = by_luid(&list, memory.read_u64_at(a[0]).unwrap_or(0)) else {
                return Some(ERROR_INVALID_PARAMETER);
            };
            let text = if name.ends_with("Alias") { adapter.friendly.clone() } else { adapter.name() };
            give_text(memory, a[1], a[2], &text, name != "ConvertInterfaceLuidToNameA")
        }
        // (name): the index, or 0.
        "if_nametoindex" => {
            let text = read_text(memory, a[0], false);
            adapters().iter().find(|a| a.name().eq_ignore_ascii_case(&text)).map_or(0, |a| a.index as u64)
        }
        // (index, buffer of IF_NAMESIZE): the buffer, or NULL.
        "if_indextoname" => match adapters().iter().find(|a| a.index == p(0)) {
            Some(adapter) if a[1] != 0 => {
                super::write_text_at(memory, a[1], &adapter.name(), false);
                a[1]
            }
            _ => 0,
        },
        // (destination, &index): the first card with an address; else the
        // loopback adapter.
        "GetBestInterface" | "GetBestInterfaceEx" => {
            if a[1] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let destination = if name == "GetBestInterface" {
                Ipv4Addr::from(u32::from_be(p(0)))
            } else {
                let bytes = memory.read_bytes_at(a[0] + 4, 4).unwrap_or_default();
                if bytes.len() == 4 { Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]) } else { Ipv4Addr::UNSPECIFIED }
            };
            let list = adapters();
            let best = if destination.is_loopback() {
                list.iter().find(|a| a.loopback())
            } else {
                list.iter().find(|a| !a.loopback() && a.up)
            };
            let Some(best) = best else {
                return Some(1231); // ERROR_NETWORK_UNREACHABLE
            };
            let _ = memory.write_u32_at(a[1], best.index);
            NO_ERROR
        }
        _ => return super::ipif::call(ctx, memory, name, a),
    })
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::net::adapters_of;
    use super::super::testing::{call, x64, Sparse};
    use super::*;
    use crate::platform::netcard::CardStatus;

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
            received: 10,
            sent: 5,
            ..CardStatus::default()
        }
    }

    /// What 32-bit programs get of IP Helper, DNS and WinHTTP's proxy
    /// functions: the same answers, in their layouts (#40).
    #[test]
    fn programs_of_32_bits_reach_the_network_functions() {
        use super::super::testing::{call32, x86};
        let _drive = netcfg::tests::Drive::new("iphlp32");
        netcfg::set_test_cards(Some(vec![qemu()]));
        let (ctx, mut m) = x86();
        // GetAdaptersInfo and GetNetworkParams ask for room first: the
        // 32-bit sizes (648 bytes an adapter).
        let _ = m.write_u32(0xC000, 0);
        assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetAdaptersInfo", &[0, 0xC000]), ERROR_BUFFER_OVERFLOW);
        assert_eq!(m.read_u32(0xC000), Some(648));
        assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetAdaptersInfo", &[0xD000, 0xC000]), NO_ERROR);
        assert_eq!(cstr(&m.read_bytes(0xD000 + 428 + 4, 16).unwrap()), "10.0.2.15");
        let _ = m.write_u32(0xC000, 0);
        assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetNetworkParams", &[0, 0xC000]), ERROR_BUFFER_OVERFLOW);
        assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetNetworkParams", &[0x10000, 0xC000]), NO_ERROR);
        assert_eq!(crate::win32::read_cstr(&mut m, 0x10000), b"OTW");
        // The identifiers and the best interface.
        assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "ConvertInterfaceIndexToLuid", &[2, 0x100]), NO_ERROR);
        assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "ConvertInterfaceLuidToIndex", &[0x100, 0x200]), NO_ERROR);
        assert_eq!(m.read_u32(0x200), Some(2));
        assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetBestInterface", &[u32::from_be_bytes([8, 8, 8, 8]).to_be(), 0xB000]), NO_ERROR);
        assert_eq!(m.read_u32(0xB000), Some(2));
        // GetAdaptersAddresses: its 32-bit layout (376 bytes an adapter
        // before the addresses it points to).
        let _ = m.write_u32(0xC100, 0);
        assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetAdaptersAddresses", &[2, 0, 0, 0, 0xC100]), ERROR_BUFFER_OVERFLOW);
        assert!(m.read_u32(0xC100).unwrap() >= 376);
        // DnsQuery's records, with 4-byte pointers.
        let _ = m.write_bytes(0x100, b"127.0.0.1\0");
        assert_eq!(call32(&ctx, &mut m, "DNSAPI.dll", "DnsQuery_A", &[0x100, 1, 0, 0, 0x300, 0]), NO_ERROR);
        let record = m.read_u32(0x300).unwrap();
        assert_ne!(record, 0);
        assert_eq!(m.read_u32(record), Some(0), "the only record");
        assert_eq!(m.read_bytes(record + 24, 4).unwrap(), [127, 0, 0, 1]);
        assert_eq!(call32(&ctx, &mut m, "DNSAPI.dll", "DnsRecordListFree", &[record, 1]), 0);
        // WinHTTP's proxy: WINHTTP_PROXY_INFO has 4-byte pointers.
        assert_eq!(call32(&ctx, &mut m, "WINHTTP.dll", "WinHttpGetDefaultProxyConfiguration", &[0x400]), 1);
        assert_eq!(m.read_u32(0x400), Some(1), "no proxy");
        assert_eq!((m.read_u32(0x404), m.read_u32(0x408)), (Some(0), Some(0)));
        // The cards' lack of an address.
        netcfg::set_test_cards(Some(vec![]));
        assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetAdaptersInfo", &[0xD000, 0xC000]), ERROR_NO_DATA);
    }

    fn cstr(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes.split(|&b| b == 0).next().unwrap()).into_owned()
    }

    #[test]
    fn adapter_info_has_the_cards_addresses() {
        let list = adapters_of(&[qemu(), CardStatus { mac: [2, 0, 0, 0, 0, 1], ..qemu() }], &|_| String::new());
        for (size, entry, addr, gateway, dhcp) in [(8u32, 704usize, 440usize, 488usize, 536usize), (4, 648, 428, 468, 508)] {
            let base = 0x4000;
            let bytes = adapter_info(&list, base, size);
            assert_eq!(bytes.len(), entry * 2, "the loopback adapter is not listed");
            assert_eq!(u64::from(u32::from_le_bytes(bytes[..4].try_into().unwrap())), base + entry as u64, "linked");
            let p = size as usize;
            assert_eq!(cstr(&bytes[addr + p..]), "10.0.2.15");
            assert_eq!(cstr(&bytes[addr + p + 16..]), "255.255.255.0");
            assert_eq!(cstr(&bytes[gateway + p..]), "10.0.2.2");
            assert_eq!(cstr(&bytes[dhcp + p..]), "10.0.2.2");
            let guid_at = if size == 8 { 12 } else { 8 };
            assert_eq!(cstr(&bytes[guid_at..]), "{4F54572D-0000-4000-8000-525400123456}");
        }
    }

    #[test]
    fn network_params_chain_the_name_servers() {
        let servers = [Ipv4Addr::new(10, 0, 2, 3), Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(9, 9, 9, 9)];
        let base = 0x8000;
        let bytes = network_params("office-pc", "corp.test", &servers, base, 8);
        assert_eq!(bytes.len(), 600 + 2 * 48);
        assert_eq!(cstr(&bytes[0..]), "office-pc");
        assert_eq!(cstr(&bytes[132..]), "corp.test");
        assert_eq!(u64::from_le_bytes(bytes[264..272].try_into().unwrap()), base as u64 + 272);
        let mut at = 272usize;
        let mut seen = Vec::new();
        loop {
            seen.push(cstr(&bytes[at + 8..]));
            let next = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
            if next == 0 {
                break;
            }
            at = (next - base as u64) as usize;
        }
        assert_eq!(seen, ["10.0.2.3", "1.1.1.1", "9.9.9.9"]);
        assert_eq!(network_params("pc", "", &[], base, 4).len(), 584);
    }

    #[test]
    fn interface_rows_and_identifiers_agree() {
        let list = adapters_of(&[qemu()], &|_| String::new());
        let card = &list[0];
        let row = if_row(card);
        assert_eq!(u64::from_le_bytes(row[0..8].try_into().unwrap()), card.luid());
        assert_eq!(u32::from_le_bytes(row[8..12].try_into().unwrap()), card.index);
        assert_eq!(&row[28..44], &"Ethernet".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()[..]);
        assert_eq!(&row[1060..1066], &card.mac);
        assert_eq!(u32::from_le_bytes(row[1156..1160].try_into().unwrap()), 1, "up");
        assert_eq!(u64::from_le_bytes(row[1216..1224].try_into().unwrap()), 10);
        assert_eq!(card.name(), "ethernet_32768");
        assert_eq!(list[1].name(), "loopback_0");
        let table = ip_addr_table(&list);
        assert_eq!(u32::from_le_bytes(table[0..4].try_into().unwrap()), 2);
        assert_eq!(&table[4..8], &[10, 0, 2, 15]);
        assert_eq!(&table[12..16], &[255, 255, 255, 0]);
    }

    #[test]
    fn programs_convert_between_the_identifiers() {
        let _drive = netcfg::tests::Drive::new("iphlp");
        netcfg::set_test_cards(Some(vec![qemu()]));
        let (ctx, mut m): (ApiContext, Sparse) = x64();
        assert_eq!(call(&ctx, &mut m, "ConvertInterfaceIndexToLuid", &[2, 0x100]), NO_ERROR);
        let luid = m.read_u64(0x100).unwrap();
        assert_eq!(luid >> 48, 6);
        assert_eq!(call(&ctx, &mut m, "ConvertInterfaceLuidToIndex", &[0x100, 0x200]), NO_ERROR);
        assert_eq!(m.read_u32(0x200), Some(2));
        assert_eq!(call(&ctx, &mut m, "ConvertInterfaceLuidToGuid", &[0x100, 0x300]), NO_ERROR);
        assert_eq!(call(&ctx, &mut m, "ConvertInterfaceGuidToLuid", &[0x300, 0x400]), NO_ERROR);
        assert_eq!(m.read_u64(0x400), Some(luid));
        assert_eq!(call(&ctx, &mut m, "ConvertInterfaceLuidToNameW", &[0x100, 0x500, 64]), NO_ERROR);
        assert_eq!(super::super::testing::read_wide(&mut m, 0x500), "ethernet_32768");
        assert_eq!(call(&ctx, &mut m, "ConvertInterfaceLuidToNameW", &[0x100, 0x500, 5]), ERROR_NOT_ENOUGH_MEMORY);
        assert_eq!(call(&ctx, &mut m, "ConvertInterfaceNameToLuidW", &[0x500, 0x600]), NO_ERROR);
        assert_eq!(m.read_u64(0x600), Some(luid));
        assert_eq!(call(&ctx, &mut m, "ConvertInterfaceLuidToAlias", &[0x100, 0x700, 64]), NO_ERROR);
        assert_eq!(super::super::testing::read_wide(&mut m, 0x700), "Ethernet");
        assert_eq!(call(&ctx, &mut m, "ConvertInterfaceIndexToLuid", &[9, 0x100]), ERROR_FILE_NOT_FOUND);
        let _ = m.write_bytes(0x800, b"ethernet_32768\0");
        assert_eq!(call(&ctx, &mut m, "if_nametoindex", &[0x800]), 2);
        // The table, the entry by index, the best interface.
        assert_eq!(call(&ctx, &mut m, "GetIfTable2", &[0x900]), NO_ERROR);
        let table = m.read_u64(0x900).unwrap() as u32;
        assert_eq!(m.read_u32(table), Some(2));
        assert_eq!(m.read_u32(table + 8 + 8), Some(2));
        assert_eq!(call(&ctx, &mut m, "FreeMibTable", &[table as u64]), NO_ERROR);
        let _ = m.write_u64(0xA000, 0);
        let _ = m.write_u32(0xA008, 1);
        assert_eq!(call(&ctx, &mut m, "GetIfEntry2", &[0xA000]), NO_ERROR);
        assert_eq!(m.read_u32(0xA000 + 1128), Some(24), "the loopback adapter");
        assert_eq!(call(&ctx, &mut m, "GetBestInterface", &[u32::from_be_bytes([8, 8, 8, 8]).to_be() as u64, 0xB000]), NO_ERROR);
        assert_eq!(m.read_u32(0xB000), Some(2));
        // GetAdaptersInfo and GetNetworkParams ask for room first.
        let _ = m.write_u32(0xC000, 0);
        assert_eq!(call(&ctx, &mut m, "GetAdaptersInfo", &[0, 0xC000]), ERROR_BUFFER_OVERFLOW);
        assert_eq!(m.read_u32(0xC000), Some(704));
        assert_eq!(call(&ctx, &mut m, "GetAdaptersInfo", &[0xD000, 0xC000]), NO_ERROR);
        let _ = m.write_u32(0xC000, 0);
        assert_eq!(call(&ctx, &mut m, "GetNetworkParams", &[0, 0xC000]), ERROR_BUFFER_OVERFLOW);
        assert_eq!(call(&ctx, &mut m, "GetNetworkParams", &[0x10000, 0xC000]), NO_ERROR);
        assert_eq!(crate::win32::read_cstr(&mut m, 0x10000), b"OTW");
        assert_eq!(call(&ctx, &mut m, "DnsFlushResolverCache", &[]), 1);
        // Without a card: no adapter information.
        netcfg::set_test_cards(Some(vec![]));
        assert_eq!(call(&ctx, &mut m, "GetAdaptersInfo", &[0xD000, 0xC000]), ERROR_NO_DATA);
    }
}
