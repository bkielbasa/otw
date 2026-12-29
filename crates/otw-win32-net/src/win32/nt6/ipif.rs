//! IP Helper's IP interfaces and unicast addresses (netioapi.h):
//! GetIpInterfaceTable, GetIpInterfaceEntry, InitializeIpInterfaceEntry
//! and the unicast and anycast address tables, over the same adapters as the rest of IP
//! Helper (`net::adapters`). OTW's network is IPv4: an interface has an
//! IPv4 row only, as GetAdaptersAddresses has no IPv6 addresses.
//!
//! The layouts, the constant fields of each row and the errors are as
//! measured on Windows (`ipif1569.c`, runs 51267425701 and 51267516939,
//! #1569): MIB_IPINTERFACE_ROW is 168 bytes and MIB_UNICASTIPADDRESS_ROW
//! 80 for 32- and 64-bit processes alike; a table is its count, then its
//! rows from offset 8. Firefox's network code asks for the interfaces'
//! MTU (NlMtu) of the interface it would send by (#1569).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::net::{adapters, Adapter};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const NO_ERROR: u64 = 0;
const ERROR_FILE_NOT_FOUND: u64 = 2;
const ERROR_NOT_ENOUGH_MEMORY: u64 = 8;
const ERROR_INVALID_PARAMETER: u64 = 87;

const AF_UNSPEC: u32 = 0;
const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;

/// MIB_IPINTERFACE_ROW's size.
pub const IP_INTERFACE_ROW: usize = 168;
/// MIB_UNICASTIPADDRESS_ROW's size.
pub const UNICAST_ROW: usize = 80;
/// Where a MIB_*_TABLE's rows start (after NumEntries, aligned to 8).
pub const TABLE_ROWS: usize = 8;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetIpInterfaceEntry" | "InitializeIpInterfaceEntry" => 1,
        "GetIpInterfaceTable" | "GetUnicastIpAddressTable" | "GetAnycastIpAddressTable" => 2,
        "ConvertLengthToIpv4Mask" | "ConvertIpv4MaskToLength" => 2,
        // The routes, neighbours and compartments; NTDLL's address text
        // (#1614); the protocol statistics (#1642).
        _ => return super::route::arg_count(name).or_else(|| super::ipaddr::arg_count(name)).or_else(|| super::ipstats::arg_count(name)),
    })
}

fn put(out: &mut [u8], at: usize, bytes: &[u8]) {
    out[at..at + bytes.len()].copy_from_slice(bytes);
}

fn put32(out: &mut [u8], at: usize, value: u32) {
    put(out, at, &value.to_le_bytes());
}

/// What InitializeIpInterfaceEntry leaves in a row: every byte 0xFF but
/// Family, InterfaceLuid, InterfaceIndex, BaseReachableTime,
/// RetransmitTime, PathMtuDiscoveryTimeout and NlMtu, which are 0.
pub fn initialized_row() -> Vec<u8> {
    let mut row = vec![0xFFu8; IP_INTERFACE_ROW];
    for (at, len) in [(0, 2), (8, 8), (16, 4), (60, 12), (152, 4)] {
        row[at..at + len].fill(0);
    }
    row
}

/// An adapter's MIB_IPINTERFACE_ROW for IPv4.
pub fn ip_interface_row(adapter: &Adapter) -> Vec<u8> {
    let mut row = vec![0u8; IP_INTERFACE_ROW];
    let card = !adapter.loopback();
    put(&mut row, 0, &(AF_INET as u16).to_le_bytes());
    put(&mut row, 8, &adapter.luid().to_le_bytes());
    put32(&mut row, 16, adapter.index);
    // MaxReassemblySize 0, InterfaceIdentifier 0; the router
    // advertisements' intervals 200 and 600.
    put32(&mut row, 32, 200);
    put32(&mut row, 36, 600);
    // Not advertising, forwarding nor weak host; an automatic metric;
    // neighbour unreachability detection on a card; managed and other
    // stateful configuration supported (IPv4's).
    row[44] = 1;
    row[45] = u8::from(card);
    row[46] = 1;
    row[47] = 1;
    put32(&mut row, 52, 2); // RouterDiscoveryBehavior: RouterDiscoveryDhcp
    put32(&mut row, 56, if card { 3 } else { 0 }); // DadTransmits
    put32(&mut row, 60, 30_000); // BaseReachableTime
    put32(&mut row, 64, 1_000); // RetransmitTime
    put32(&mut row, 68, 600_000); // PathMtuDiscoveryTimeout
    put32(&mut row, 72, 1); // LinkLocalAddressBehavior: LinkLocalDelayed
    put32(&mut row, 76, 6_500); // LinkLocalAddressTimeout
    // ZoneIndices: the interface's for the interface, link, subnet and
    // admin scopes (the loopback's all but global), 1 for the wider ones
    // and none for the global scope (14).
    for scope in 0..16 {
        let zone = if scope == 14 { 0 } else if scope < 4 || !card { adapter.index } else { 1 };
        put32(&mut row, 80 + 4 * scope, zone);
    }
    put32(&mut row, 144, 64); // SitePrefixLength
    // The metric GetAdaptersAddresses gives (Ipv4Metric), the MTU (the
    // loopback's 0xFFFFFFFF).
    put32(&mut row, 148, if card { 25 } else { 75 });
    put32(&mut row, 152, adapter.mtu);
    row[156] = u8::from(adapter.up);
    // Not waking on patterns; neighbour and router discovery on a card.
    row[158] = u8::from(card);
    row[159] = u8::from(card);
    put32(&mut row, 160, 30_000); // ReachableTime (Windows' is random about the base)
    // The offloads (NL_INTERFACE_OFFLOAD_ROD's bits).
    row[164] = if card { 0xBF } else { 0x1C };
    row[165] = if card { 0x1F } else { 0x1C };
    row
}

/// The adapters in interface index order (the loopback one first, as
/// Windows lists them).
fn by_index() -> Vec<Adapter> {
    let mut list = adapters();
    list.sort_by_key(|a| a.index);
    list
}

/// A MIB_IPINTERFACE_TABLE of `family`'s rows.
pub fn ip_interface_table(adapters: &[Adapter], family: u32) -> Vec<u8> {
    let rows: Vec<&Adapter> = if family == AF_INET6 { Vec::new() } else { adapters.iter().collect() };
    let mut table = vec![0u8; TABLE_ROWS];
    put32(&mut table, 0, rows.len() as u32);
    for adapter in rows {
        table.extend(ip_interface_row(adapter));
    }
    table
}

/// An adapter's MIB_UNICASTIPADDRESS_ROW, if it has an address.
pub fn unicast_row(adapter: &Adapter) -> Option<Vec<u8>> {
    let (address, prefix) = adapter.address?;
    let mut row = vec![0u8; UNICAST_ROW];
    put(&mut row, 0, &(AF_INET as u16).to_le_bytes());
    put(&mut row, 4, &address.octets());
    put(&mut row, 32, &adapter.luid().to_le_bytes());
    put32(&mut row, 40, adapter.index);
    // IpPrefixOriginManual 1 / Dhcp 3 (loopback: WellKnown 2), the
    // suffix's likewise, as GetAdaptersAddresses says.
    let origin: u32 = if adapter.loopback() { 2 } else if adapter.dhcp { 3 } else { 1 };
    put32(&mut row, 44, origin);
    put32(&mut row, 48, origin);
    put32(&mut row, 52, u32::MAX); // infinite lifetimes
    put32(&mut row, 56, u32::MAX);
    row[60] = prefix;
    put32(&mut row, 64, 4); // IpDadStatePreferred
    Some(row)
}

/// A table in a block of OTW's (below 4 GiB), its pointer written at the
/// program's `out` whole: a 64-bit program's may be above 4 GiB (#2028).
fn give_table(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, table: &[u8]) -> u64 {
    let va = super::alloc(ctx, table.len() as u32);
    if va == 0 {
        return ERROR_NOT_ENOUGH_MEMORY;
    }
    let _ = memory.write_bytes(va, table);
    let _ = memory.write_ptr_at(out, u64::from(va));
    NO_ERROR
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // (family, &table): a table the caller frees with FreeMibTable.
        // A family other than AF_UNSPEC, AF_INET and AF_INET6, or no
        // pointer: ERROR_INVALID_PARAMETER, the pointer left as it was.
        // No interface has an anycast address, as on a Windows machine
        // none was given to: an empty table, not ERROR_NOT_FOUND (#2840,
        // `uia2839.c`; Java lists the interfaces so).
        "GetIpInterfaceTable" | "GetUnicastIpAddressTable" | "GetAnycastIpAddressTable" => {
            let family = p(0) & 0xFFFF;
            if !matches!(family, AF_UNSPEC | AF_INET | AF_INET6) || a[1] == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let list = by_index();
            let table = if name == "GetIpInterfaceTable" {
                ip_interface_table(&list, family)
            } else if name == "GetAnycastIpAddressTable" {
                vec![0u8; TABLE_ROWS]
            } else {
                let rows: Vec<Vec<u8>> = if family == AF_INET6 { Vec::new() } else { list.iter().filter_map(unicast_row).collect() };
                let mut table = vec![0u8; TABLE_ROWS];
                put32(&mut table, 0, rows.len() as u32);
                rows.into_iter().for_each(|row| table.extend(row));
                table
            };
            give_table(ctx, memory, a[1], &table)
        }
        // (length, &mask): the netmask in network order. Past 32 bits:
        // ERROR_INVALID_PARAMETER and a mask of all ones (#2840,
        // `mask2840.c`; Java lists the interfaces so).
        "ConvertLengthToIpv4Mask" => {
            let length = p(0);
            let mask = u32::MAX.checked_shl(32u32.saturating_sub(length)).unwrap_or(0);
            let _ = memory.write_bytes_at(a[1], &mask.to_be_bytes());
            if length > 32 { ERROR_INVALID_PARAMETER } else { NO_ERROR }
        }
        // (mask, &length): its leading ones, a byte. A mask with a hole:
        // ERROR_INVALID_PARAMETER, the length left as it was.
        "ConvertIpv4MaskToLength" => {
            let mask = u32::from_be_bytes(p(0).to_le_bytes());
            if mask.leading_ones() + mask.trailing_zeros() < 32 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let _ = memory.write_bytes_at(a[1], &[mask.leading_ones() as u8]);
            NO_ERROR
        }
        // (&row): the row of its Family's interface named by its
        // InterfaceLuid, else its InterfaceIndex. Family AF_INET or
        // AF_INET6 only, and one of the two: else ERROR_INVALID_PARAMETER;
        // an interface there is none of ERROR_FILE_NOT_FOUND. (The row
        // whole, #2028.)
        "GetIpInterfaceEntry" => {
            let row = a[0];
            if row == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let family = memory.read_u32_at(row).unwrap_or(0) & 0xFFFF;
            let luid = memory.read_u64_at(row + 8).unwrap_or(0);
            let index = memory.read_u32_at(row + 16).unwrap_or(0);
            if !matches!(family, AF_INET | AF_INET6) || (luid == 0 && index == 0) {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let list = adapters();
            let found = if luid != 0 { list.iter().find(|a| a.luid() == luid) } else { list.iter().find(|a| a.index == index) };
            let Some(adapter) = found.filter(|_| family == AF_INET) else {
                return Some(ERROR_FILE_NOT_FOUND);
            };
            let _ = memory.write_bytes_at(row, &ip_interface_row(adapter));
            NO_ERROR
        }
        "InitializeIpInterfaceEntry" => {
            if a[0] != 0 {
                let _ = memory.write_bytes_at(a[0], &initialized_row());
            }
            0
        }
        _ => {
            return super::route::call(ctx, memory, name, a)
                .or_else(|| super::ipaddr::call(memory, name, a))
                .or_else(|| super::ipstats::call(ctx, memory, name, a))
        }
    })
}

#[cfg(test)]
#[path = "ipif_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ipif_high_tests.rs"]
mod high_tests;
