//! IP Helper's routes and neighbours (netioapi.h): GetIpForwardTable2 and
//! GetBestRoute2, GetIpNetTable2, GetIpNetEntry2 and ResolveIpNetEntry2;
//! and the thread's network compartment (GetCurrentThreadCompartmentId,
//! SetCurrentThreadCompartmentId, GetDefaultCompartmentId). The .NET
//! runtime's networking imports them (#1614).
//!
//! All of it comes from the adapters the rest of IP Helper describes
//! (`net::adapters`: the kernel's cards with their address, prefix and
//! gateway, and the loopback adapter), so the routes agree with
//! GetAdaptersAddresses and GetIpInterfaceTable. OTW's network is IPv4.
//!
//! As measured on Windows (`iphlp1614.c`, runs 51314872899 and
//! 51315936867, #1614): MIB_IPFORWARD_ROW2 is 104 bytes, MIB_IPNET_ROW2
//! 88 and SOCKADDR_INET 28 in 32- and 64-bit processes alike, a table's
//! rows from offset 8. An interface with an address has the routes
//! Windows gives one: the default route through its gateway, its subnet,
//! its own address, its subnet's broadcast address, 224.0.0.0/4 and
//! 255.255.255.255; the loopback interface 127.0.0.0/8, 127.0.0.1,
//! 127.255.255.255, 224.0.0.0/4 and 255.255.255.255; sorted by
//! destination, then interface. GetBestRoute2 of a v4-mapped IPv6
//! destination (::ffff:a.b.c.d) is the IPv4 route to its address made
//! IPv6 (`iphlp1614.c r1642`, run 51329895686, #1644): the destination
//! ::ffff:d/(96 + its prefix), the next hop and the source ::ffff: theirs,
//! the rest of the row as it was; the interface named is not asked; `::`
//! is ERROR_NOT_FOUND. Windows' IPv6 table has ::1/128 and ff00::/8 on the
//! loopback interface and fe80::/64, the link-local address /128 and
//! ff00::/8 on a card; OTW has no IPv6 addresses or sockets, so its IPv6
//! table is empty and other IPv6 destinations have no route. The
//! neighbours are the permanent ones
//! Windows lists for such an interface (its broadcast addresses and the
//! multicast groups 224.0.0.22 and 224.0.0.252; 224.0.0.22 on the loopback
//! interface). The kernel's own ARP cache is not reachable from here, so
//! a neighbour that must be asked (the gateway) is not listed, and
//! ResolveIpNetEntry2 of one answers as for a neighbour that does not
//! answer (ERROR_BAD_NET_NAME) (#1641).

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
const ERROR_BAD_NET_NAME: u64 = 67;
const ERROR_INVALID_PARAMETER: u64 = 87;
const ERROR_NOT_FOUND: u64 = 1168;
const ERROR_NETWORK_UNREACHABLE: u64 = 1231;

const AF_UNSPEC: u16 = 0;
const AF_INET: u16 = 2;
const AF_INET6: u16 = 23;

/// MIB_IPFORWARD_ROW2's size.
pub const FORWARD_ROW: usize = 104;
/// MIB_IPNET_ROW2's size.
pub const NET_ROW: usize = 88;
/// SOCKADDR_INET's size.
pub const SOCKADDR_INET: usize = 28;
/// Where a table's rows start.
pub const TABLE_ROWS: usize = 8;

/// MIB_IPPROTO_LOCAL / MIB_IPPROTO_NETMGMT.
const PROTO_LOCAL: u32 = 2;
const PROTO_NETMGMT: u32 = 3;
/// NlroManual / NlroWellKnown.
const ORIGIN_MANUAL: u32 = 0;
const ORIGIN_WELL_KNOWN: u32 = 1;
/// NlnsPermanent.
const PERMANENT: u32 = 6;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetCurrentThreadCompartmentId" | "GetDefaultCompartmentId" => 0,
        "SetCurrentThreadCompartmentId" | "GetIpNetEntry2" => 1,
        "GetIpForwardTable2" | "GetIpNetTable2" | "ResolveIpNetEntry2" => 2,
        "GetBestRoute2" => 7,
        _ => return None,
    })
}

fn put(out: &mut [u8], at: usize, bytes: &[u8]) {
    out[at..at + bytes.len()].copy_from_slice(bytes);
}

fn put32(out: &mut [u8], at: usize, value: u32) {
    put(out, at, &value.to_le_bytes());
}

/// A SOCKADDR_INET of an IPv4 address (port 0).
fn sockaddr(out: &mut [u8], at: usize, address: Ipv4Addr) {
    put(out, at, &AF_INET.to_le_bytes());
    put(out, at + 4, &address.octets());
}

/// The metric GetIpInterfaceTable gives an interface (`ipif`).
fn interface_metric(adapter: &Adapter) -> u32 {
    if adapter.loopback() { 75 } else { 25 }
}

/// An interface's address: the loopback one's 127.0.0.1.
fn address_of(adapter: &Adapter) -> Option<(Ipv4Addr, u8)> {
    if adapter.loopback() {
        return Some((Ipv4Addr::LOCALHOST, 8));
    }
    adapter.address.filter(|_| adapter.up)
}

/// A route of MIB_IPFORWARD_ROW2.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub index: u32,
    pub luid: u64,
    pub destination: Ipv4Addr,
    pub prefix: u8,
    pub next_hop: Ipv4Addr,
    pub metric: u32,
    pub protocol: u32,
    pub loopback: bool,
    pub immortal: bool,
    pub origin: u32,
    /// The interface's metric, which a choice between routes adds.
    pub interface_metric: u32,
}

impl Route {
    /// A well-known route (the multicast groups' 224.0.0.0/4).
    pub fn well_known(&self) -> bool {
        self.origin == ORIGIN_WELL_KNOWN
    }
}

/// The IPv4 routes of `list`, as Windows lists them.
pub fn routes(list: &[Adapter]) -> Vec<Route> {
    let mut out = Vec::new();
    for adapter in list {
        let Some((address, prefix)) = address_of(adapter) else { continue };
        let route = |destination: Ipv4Addr, prefix: u8, loopback: bool, origin: u32| Route {
            index: adapter.index,
            luid: adapter.luid(),
            destination,
            prefix,
            next_hop: Ipv4Addr::UNSPECIFIED,
            metric: 256,
            protocol: PROTO_LOCAL,
            loopback,
            immortal: false,
            origin,
            interface_metric: interface_metric(adapter),
        };
        let mask = u32::from(netcfg::mask(prefix));
        let network = Ipv4Addr::from(u32::from(address) & mask);
        let broadcast = Ipv4Addr::from(u32::from(address) | !mask);
        if adapter.loopback() {
            out.push(route(network, prefix, false, ORIGIN_MANUAL));
            out.push(route(address, 32, true, ORIGIN_MANUAL));
            out.push(route(broadcast, 32, true, ORIGIN_MANUAL));
        } else {
            // The gateway's default route (a DHCP lease's or one set by
            // hand: the network's, MIB_IPPROTO_NETMGMT, immortal; its
            // metric 0, as on Windows Server 2022; 2025's is 1).
            if let Some(gateway) = adapter.gateway {
                out.push(Route { next_hop: gateway, metric: 0, protocol: PROTO_NETMGMT, immortal: true, ..route(Ipv4Addr::UNSPECIFIED, 0, false, ORIGIN_MANUAL) });
            }
            out.push(route(network, prefix, false, ORIGIN_MANUAL));
            out.push(route(address, 32, true, ORIGIN_MANUAL));
            if broadcast != address {
                out.push(route(broadcast, 32, true, ORIGIN_MANUAL));
            }
        }
        out.push(route(Ipv4Addr::new(224, 0, 0, 0), 4, false, ORIGIN_WELL_KNOWN));
        out.push(route(Ipv4Addr::BROADCAST, 32, true, ORIGIN_MANUAL));
    }
    out.sort_by_key(|r| (u32::from(r.destination), r.prefix, r.index));
    out
}

/// A route's MIB_IPFORWARD_ROW2.
pub fn route_row(route: &Route) -> Vec<u8> {
    let mut row = vec![0u8; FORWARD_ROW];
    put(&mut row, 0, &route.luid.to_le_bytes());
    put32(&mut row, 8, route.index);
    sockaddr(&mut row, 12, route.destination);
    row[40] = route.prefix;
    sockaddr(&mut row, 44, route.next_hop);
    // Infinite lifetimes; the metric; the protocol.
    put32(&mut row, 76, u32::MAX);
    put32(&mut row, 80, u32::MAX);
    put32(&mut row, 84, route.metric);
    put32(&mut row, 88, route.protocol);
    row[92] = u8::from(route.loopback);
    row[93] = 1; // AutoconfigureAddress
    row[95] = u8::from(route.immortal);
    // Age: seconds since the route came (since the start, here).
    put32(&mut row, 96, (crate::win32::clock::uptime_ms() / 1000).max(1) as u32);
    put32(&mut row, 100, route.origin);
    row
}

/// A neighbour of MIB_IPNET_ROW2.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Neighbour {
    pub index: u32,
    pub luid: u64,
    pub address: Ipv4Addr,
    /// Its link-layer address (none on the loopback interface).
    pub mac: Vec<u8>,
    pub state: u32,
}

/// The Ethernet address of an IPv4 multicast group.
fn multicast_mac(address: Ipv4Addr) -> Vec<u8> {
    let o = address.octets();
    vec![0x01, 0x00, 0x5E, o[1] & 0x7F, o[2], o[3]]
}

/// The permanent neighbours of `list`, as Windows lists them.
pub fn neighbours(list: &[Adapter]) -> Vec<Neighbour> {
    let mut out = Vec::new();
    let igmp = Ipv4Addr::new(224, 0, 0, 22);
    let llmnr = Ipv4Addr::new(224, 0, 0, 252);
    for adapter in list {
        let Some((address, prefix)) = address_of(adapter) else { continue };
        let entry = |address: Ipv4Addr, mac: Vec<u8>| Neighbour { index: adapter.index, luid: adapter.luid(), address, mac, state: PERMANENT };
        if adapter.loopback() {
            out.push(entry(igmp, Vec::new()));
            continue;
        }
        let broadcast = Ipv4Addr::from(u32::from(address) | !u32::from(netcfg::mask(prefix)));
        if broadcast != address {
            out.push(entry(broadcast, vec![0xFF; 6]));
        }
        out.push(entry(igmp, multicast_mac(igmp)));
        out.push(entry(llmnr, multicast_mac(llmnr)));
        out.push(entry(Ipv4Addr::BROADCAST, vec![0xFF; 6]));
    }
    out.sort_by_key(|n| (n.index, u32::from(n.address)));
    out
}

/// A neighbour's MIB_IPNET_ROW2.
pub fn net_row(n: &Neighbour) -> Vec<u8> {
    let mut row = vec![0u8; NET_ROW];
    sockaddr(&mut row, 0, n.address);
    put32(&mut row, 28, n.index);
    put(&mut row, 32, &n.luid.to_le_bytes());
    put(&mut row, 40, &n.mac);
    put32(&mut row, 72, n.mac.len() as u32);
    put32(&mut row, 76, n.state);
    row
}

/// The rows in a block of OTW's (below 4 GiB), its pointer written at the
/// program's `out` whole. Every address of the program's here is whole: a
/// 64-bit program's rows, addresses and outs may be above 4 GiB (#2028).
fn table(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, rows: &[Vec<u8>]) -> u64 {
    let mut bytes = vec![0u8; TABLE_ROWS];
    put32(&mut bytes, 0, rows.len() as u32);
    rows.iter().for_each(|row| bytes.extend(row));
    let va = super::alloc(ctx, bytes.len() as u32);
    if va == 0 {
        return ERROR_NOT_ENOUGH_MEMORY;
    }
    let _ = memory.write_bytes(va, &bytes);
    let _ = memory.write_ptr_at(out, u64::from(va));
    NO_ERROR
}

/// The interface a call names by its LUID (when not 0), else its index
/// (when not 0): `Ok(None)` for neither, ERROR_FILE_NOT_FOUND for one
/// there is none of (measured for an index).
fn named(list: &[Adapter], luid: u64, index: u32) -> Result<Option<&Adapter>, u64> {
    if luid != 0 {
        return list.iter().find(|a| a.luid() == luid).map(Some).ok_or(ERROR_FILE_NOT_FOUND);
    }
    if index != 0 {
        return list.iter().find(|a| a.index == index).map(Some).ok_or(ERROR_FILE_NOT_FOUND);
    }
    Ok(None)
}

fn read_v4(memory: &mut dyn GuestMemory, sockaddr: u64) -> Ipv4Addr {
    let b = memory.read_bytes_at(sockaddr + 4, 4).unwrap_or_default();
    if b.len() == 4 { Ipv4Addr::new(b[0], b[1], b[2], b[3]) } else { Ipv4Addr::UNSPECIFIED }
}

fn family(memory: &mut dyn GuestMemory, sockaddr: u64) -> u16 {
    memory.read_bytes_at(sockaddr, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn on_link(address: Ipv4Addr, (own, prefix): (Ipv4Addr, u8)) -> bool {
    let mask = u32::from(netcfg::mask(prefix));
    u32::from(address) & mask == u32::from(own) & mask
}

/// GetBestRoute2's choice for `destination` among `list`'s interfaces
/// (only `only`, when it names one): the route and the interface.
pub fn best_route(list: &[Adapter], only: Option<u32>, destination: Ipv4Addr) -> Option<Route> {
    routes(list)
        .into_iter()
        .filter(|r| only.is_none_or(|index| r.index == index))
        .filter(|r| on_link(destination, (r.destination, r.prefix)))
        .min_by_key(|r| (core::cmp::Reverse(r.prefix), r.metric + r.interface_metric, r.index))
}

/// (interface LUID, interface index, source, destination, options,
/// &route, &source): the route a packet to the destination takes and the
/// address it is sent from.
fn get_best_route(memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (destination, row_out, source_out) = (a[3], a[5], a[6]);
    if destination == 0 || row_out == 0 || source_out == 0 || !matches!(family(memory, destination), AF_INET | AF_INET6) {
        return ERROR_INVALID_PARAMETER;
    }
    // Past its checks, both answers are zeroed whatever comes.
    let _ = memory.write_bytes_at(row_out, &[0; FORWARD_ROW]);
    let _ = memory.write_bytes_at(source_out, &[0; SOCKADDR_INET]);
    let list = adapters();
    let luid = if a[0] == 0 { 0 } else { memory.read_u64_at(a[0]).unwrap_or(0) };
    let mut only = match named(&list, luid, a[1] as u32) {
        Ok(found) => found.map(|a| a.index),
        // An unknown LUID: ERROR_NOT_FOUND; an unknown index:
        // ERROR_FILE_NOT_FOUND.
        Err(code) => return if luid != 0 { ERROR_NOT_FOUND } else { code },
    };
    // An IPv6 destination: `::` is ERROR_NOT_FOUND; a v4-mapped one
    // (::ffff:a.b.c.d) takes the IPv4 route to its address, made IPv6
    // below, whichever interface is named (measured with the loopback
    // one's index: the card's route). OTW has no IPv6 of its own (#1644):
    // the other IPv6 destinations have no route.
    let mapped = family(memory, destination) == AF_INET6;
    let to = if mapped {
        let v6 = read_v6(memory, destination);
        if v6 == [0; 16] {
            return ERROR_NOT_FOUND;
        }
        let Some(to) = v4_mapped(&v6) else { return ERROR_NETWORK_UNREACHABLE };
        only = None;
        to
    } else {
        read_v4(memory, destination)
    };
    // A source address names the interface that has it (to a v4-mapped
    // destination, an IPv4 or v4-mapped one; another IPv6 one is
    // ERROR_INVALID_PARAMETER).
    let source_family = if a[2] == 0 { AF_UNSPEC } else { family(memory, a[2]) };
    if source_family != AF_UNSPEC {
        let source = match source_family {
            AF_INET => Some(read_v4(memory, a[2])),
            AF_INET6 if mapped => match v4_mapped(&read_v6(memory, a[2])) {
                Some(source) => Some(source),
                None => return ERROR_INVALID_PARAMETER,
            },
            _ => None,
        };
        let owner = source.and_then(|source| list.iter().find(|a| address_of(a).is_some_and(|(own, _)| own == source)));
        match owner {
            Some(owner) if only.is_none_or(|index| index == owner.index) => only = Some(owner.index),
            Some(_) => return ERROR_NETWORK_UNREACHABLE,
            None => return ERROR_NOT_FOUND,
        }
    }
    let status = best_v4(memory, &list, only, to, row_out, source_out);
    if mapped && status == NO_ERROR {
        // The route made IPv6: its destination ::ffff:d/(96 + prefix),
        // its next hop and the source ::ffff: theirs.
        let prefix = memory.read_bytes_at(row_out + 40, 1).map_or(0, |b| b[0]);
        let _ = memory.write_bytes_at(row_out + 40, &[prefix.saturating_add(96)]);
        for at in [row_out + 12, row_out + 44, source_out] {
            make_mapped(memory, at);
        }
    }
    status
}

/// The IPv4 address of a v4-mapped IPv6 address (::ffff:a.b.c.d).
fn v4_mapped(v6: &[u8; 16]) -> Option<Ipv4Addr> {
    (v6[..10] == [0; 10] && v6[10..12] == [0xFF, 0xFF]).then(|| Ipv4Addr::new(v6[12], v6[13], v6[14], v6[15]))
}

fn read_v6(memory: &mut dyn GuestMemory, sockaddr: u64) -> [u8; 16] {
    memory.read_bytes_at(sockaddr + 8, 16).and_then(|b| b.try_into().ok()).unwrap_or([0; 16])
}

/// The IPv4 SOCKADDR_INET at `at` made its v4-mapped IPv6 one (the port
/// kept).
fn make_mapped(memory: &mut dyn GuestMemory, at: u64) {
    let Some(v4) = memory.read_bytes_at(at, 8) else { return };
    let mut bytes = [0u8; SOCKADDR_INET];
    bytes[..2].copy_from_slice(&AF_INET6.to_le_bytes());
    bytes[2..4].copy_from_slice(&v4[2..4]);
    bytes[18..20].copy_from_slice(&[0xFF, 0xFF]);
    bytes[20..24].copy_from_slice(&v4[4..8]);
    let _ = memory.write_bytes_at(at, &bytes);
}

/// GetBestRoute2's answer for the IPv4 destination `to` through `only`
/// (when it names an interface), written to the row and the source.
fn best_v4(memory: &mut dyn GuestMemory, list: &[Adapter], only: Option<u32>, to: Ipv4Addr, row_out: u64, source_out: u64) -> u64 {
    let interface = |index: u32| list.iter().find(|a| a.index == index);
    // A loopback address by another interface: ERROR_INVALID_PARAMETER.
    if to.is_loopback() && only.and_then(interface).is_some_and(|a| !a.loopback()) {
        return ERROR_INVALID_PARAMETER;
    }
    let source = |memory: &mut dyn GuestMemory, adapter: &Adapter| {
        let mut bytes = vec![0u8; SOCKADDR_INET];
        sockaddr(&mut bytes, 0, address_of(adapter).map_or(Ipv4Addr::UNSPECIFIED, |(a, _)| a));
        let _ = memory.write_bytes_at(source_out, &bytes);
    };
    // A multicast group: a row of nothing but its two families, the
    // source of the first card.
    if to.is_multicast() {
        let from = list.iter().filter(|a| only.is_none_or(|i| a.index == i) && address_of(a).is_some()).min_by_key(|a| a.loopback());
        let Some(from) = from else { return ERROR_NETWORK_UNREACHABLE };
        let _ = memory.write_bytes_at(row_out + 12, &AF_INET.to_le_bytes());
        let _ = memory.write_bytes_at(row_out + 44, &AF_INET.to_le_bytes());
        source(memory, from);
        return NO_ERROR;
    }
    let Some(route) = best_route(list, only, to) else {
        return ERROR_NETWORK_UNREACHABLE;
    };
    let _ = memory.write_bytes_at(row_out, &route_row(&route));
    if let Some(adapter) = interface(route.index) {
        source(memory, adapter);
    }
    NO_ERROR
}

/// (&row): the neighbour named by its address and interface (LUID, else
/// index, else any), from the neighbour table.
fn get_net_entry(memory: &mut dyn GuestMemory, row: u64) -> u64 {
    if row == 0 || !matches!(family(memory, row), AF_INET | AF_INET6) {
        return ERROR_INVALID_PARAMETER;
    }
    let list = adapters();
    let luid = memory.read_u64_at(row + 32).unwrap_or(0);
    let index = memory.read_u32_at(row + 28).unwrap_or(0);
    let only = match named(&list, luid, index) {
        Ok(found) => found.map(|a| a.index),
        Err(code) => return code,
    };
    if family(memory, row) == AF_INET6 {
        return ERROR_NOT_FOUND;
    }
    let address = read_v4(memory, row);
    let found = neighbours(&list).into_iter().find(|n| n.address == address && only.is_none_or(|i| n.index == i));
    let Some(found) = found else { return ERROR_NOT_FOUND };
    let _ = memory.write_bytes_at(row, &net_row(&found));
    NO_ERROR
}

/// (&row, source): the neighbour's link-layer address. The loopback
/// interface has every address, permanently, without one; a card its own
/// address and the broadcast addresses at its own MAC, a multicast group
/// at the group's. A neighbour that must be asked is not reachable here
/// (#1641): ERROR_BAD_NET_NAME, as for one that does not answer (Windows
/// after its ARP retries, some seconds).
fn resolve_net_entry(memory: &mut dyn GuestMemory, row: u64) -> u64 {
    if row == 0 || !matches!(family(memory, row), AF_INET | AF_INET6) {
        return ERROR_INVALID_PARAMETER;
    }
    let list = adapters();
    let luid = memory.read_u64_at(row + 32).unwrap_or(0);
    let index = memory.read_u32_at(row + 28).unwrap_or(0);
    let v6 = family(memory, row) == AF_INET6;
    let address = read_v4(memory, row);
    let interface = match named(&list, luid, index) {
        Ok(Some(found)) => Some(found),
        Ok(None) if v6 => None,
        // Neither: the interface the route to it takes.
        Ok(None) => best_route(&list, None, address).and_then(|r| list.iter().find(|a| a.index == r.index)),
        Err(code) => return code,
    };
    let Some(interface) = interface else { return ERROR_BAD_NET_NAME };
    // Found by its route, the interface's index is in the row whatever
    // comes (Windows' row of a neighbour that did not answer has it).
    if luid == 0 && index == 0 {
        let _ = memory.write_u32_at(row + 28, interface.index);
    }
    let answer = |mac: Vec<u8>| Neighbour { index: interface.index, luid: interface.luid(), address, mac, state: PERMANENT };
    let found = if interface.loopback() {
        Some(answer(Vec::new()))
    } else {
        match address_of(interface) {
            Some(own) if !v6 => {
                let broadcast = Ipv4Addr::from(u32::from(own.0) | !u32::from(netcfg::mask(own.1)));
                if address == own.0 || address == broadcast || address == Ipv4Addr::BROADCAST {
                    Some(answer(interface.mac.to_vec()))
                } else if address.is_multicast() {
                    Some(answer(multicast_mac(address)))
                } else {
                    None
                }
            }
            _ => None,
        }
    };
    let Some(found) = found else { return ERROR_BAD_NET_NAME };
    // The row as Windows fills it: the address as given (an IPv6 one on
    // the loopback interface too), the rest from the neighbour.
    let given = memory.read_bytes_at(row, SOCKADDR_INET).unwrap_or_default();
    let mut bytes = net_row(&found);
    if given.len() == SOCKADDR_INET {
        bytes[..SOCKADDR_INET].copy_from_slice(&given);
        bytes[2..4].fill(0);
    }
    let _ = memory.write_bytes_at(row, &bytes);
    NO_ERROR
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // The default compartment, the only one there is: its id 1. Both
        // set the last error to 0, as on Windows.
        "GetCurrentThreadCompartmentId" => {
            super::set_error(ctx, 0);
            1
        }
        "GetDefaultCompartmentId" => 1,
        // (id): 0 and 1 name the default compartment; another one there
        // is none of: ERROR_NOT_FOUND.
        "SetCurrentThreadCompartmentId" => {
            super::set_error(ctx, 0);
            if p(0) <= 1 { NO_ERROR } else { ERROR_NOT_FOUND }
        }
        // (family, &table): a table the caller frees with FreeMibTable.
        // IPv6's is empty. A family there is none of, or no pointer:
        // ERROR_INVALID_PARAMETER (GetIpNetTable2's pointer changed).
        "GetIpForwardTable2" | "GetIpNetTable2" => {
            let family = p(0) as u16;
            if !matches!(family, AF_UNSPEC | AF_INET | AF_INET6) || a[1] == 0 {
                if name == "GetIpNetTable2" && a[1] != 0 {
                    let _ = memory.write_ptr_at(a[1], 0);
                }
                return Some(ERROR_INVALID_PARAMETER);
            }
            let list = adapters();
            let rows: Vec<Vec<u8>> = match (family, name) {
                (AF_INET6, _) => Vec::new(),
                (_, "GetIpForwardTable2") => routes(&list).iter().map(route_row).collect(),
                _ => neighbours(&list).iter().map(net_row).collect(),
            };
            table(ctx, memory, a[1], &rows)
        }
        "GetBestRoute2" => get_best_route(memory, a),
        "GetIpNetEntry2" => get_net_entry(memory, a[0]),
        "ResolveIpNetEntry2" => resolve_net_entry(memory, a[0]),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "route_tests.rs"]
mod tests;
