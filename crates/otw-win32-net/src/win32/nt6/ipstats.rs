//! IP Helper's protocol statistics: GetIpStatistics(Ex),
//! GetTcpStatistics(Ex), GetUdpStatistics(Ex) and GetIcmpStatistics(Ex),
//! which the .NET runtime's System.Net.NetworkInformation looks up by name
//! (IPGlobalProperties' IPv4/IPv6 statistics, #1642).
//!
//! As measured on Windows (`iphlp1614.c r1642`, run 51329895686, Server
//! 2025 and 2022, x86 and x64 alike): MIB_IPSTATS is 92 bytes, MIB_TCPSTATS
//! 60, MIB_UDPSTATS 20, MIB_ICMP 104 and MIB_ICMP_EX 2064 (two
//! MIBICMPSTATS_EX of 1032: dwMsgs, dwErrors, 256 type counts). A NULL
//! structure is ERROR_INVALID_PARAMETER; a family other than AF_INET and
//! AF_INET6 ERROR_INVALID_PARAMETER for the IP and ICMP calls and
//! ERROR_NOT_SUPPORTED for the TCP and UDP ones; a failure leaves the
//! structure and the last error alone, success sets the last error to 0.
//! The non-Ex forms are the Ex ones of AF_INET. The settings are Windows':
//! not forwarding (2), a default TTL of 128, a reassembly timeout of 60;
//! TCP's Van Jacobson retransmission (4), RtoMin 5, RtoMax and MaxConn
//! 0xFFFFFFFF (dynamic), the same for both families.
//!
//! The numbers come from what OTW has: the interfaces of the family
//! (dwNumIf: GetIpInterfaceTable's count, as on Windows), their unicast
//! addresses (dwNumAddr; Windows counts more there, 15 on a runner with 3
//! unicast addresses), the routes but the well-known multicast ones
//! (dwNumRoutes: Windows' count for IPv6; for IPv4 it gave one less), and
//! the cards' frames as the datagrams received, delivered and sent. OTW
//! has no IPv6, so IPv6's counts are 0; TCP's, UDP's and ICMP's counters
//! are 0 (the kernel's stack does not count them for programs).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::net::{adapters, Adapter};
use crate::win32::{ApiContext, GuestMemory};

const NO_ERROR: u64 = 0;
const ERROR_NOT_SUPPORTED: u64 = 50;
const ERROR_INVALID_PARAMETER: u64 = 87;

const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;

/// The structures' sizes.
pub const IP_STATS: usize = 92;
pub const TCP_STATS: usize = 60;
pub const UDP_STATS: usize = 20;
pub const ICMP: usize = 104;
pub const ICMP_EX: usize = 2064;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetIpStatistics" | "GetTcpStatistics" | "GetUdpStatistics" | "GetIcmpStatistics" => 1,
        "GetIpStatisticsEx" | "GetTcpStatisticsEx" | "GetUdpStatisticsEx" | "GetIcmpStatisticsEx" => 2,
        _ => return None,
    })
}

fn dwords(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// MIB_IPSTATS of `family` for `list`.
pub fn ip_stats(list: &[Adapter], family: u32) -> Vec<u8> {
    let mut d = [0u32; IP_STATS / 4];
    d[0] = 2; // MIB_IP_NOT_FORWARDING
    d[1] = 128; // dwDefaultTTL
    d[13] = 60; // dwReasmTimeout
    if family == AF_INET {
        let cards = list.iter().filter(|a| !a.loopback());
        let (received, sent) = cards.fold((0u64, 0u64), |(r, s), a| (r + a.received, s + a.sent));
        d[2] = received as u32; // dwInReceives
        d[8] = received as u32; // dwInDelivers
        d[9] = sent as u32; // dwOutRequests
        d[20] = list.len() as u32; // dwNumIf
        d[21] = list.iter().filter(|a| super::ipif::unicast_row(a).is_some()).count() as u32; // dwNumAddr
        d[22] = super::route::routes(list).iter().filter(|r| !r.well_known()).count() as u32; // dwNumRoutes
    }
    dwords(&d)
}

/// MIB_TCPSTATS (either family).
pub fn tcp_stats() -> Vec<u8> {
    let mut d = [0u32; TCP_STATS / 4];
    d[0] = 4; // MIB_TCP_RTO_VANJ
    d[1] = 5; // dwRtoMin
    d[2] = u32::MAX; // dwRtoMax
    d[3] = u32::MAX; // dwMaxConn: dynamic
    dwords(&d)
}

/// (structure, family): the statistics; `None` for a call of another
/// name.
fn statistics(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, out: u32, family: u32) -> Option<u64> {
    let base = name.strip_suffix("Ex").unwrap_or(name);
    if out == 0 {
        return Some(ERROR_INVALID_PARAMETER);
    }
    if family != AF_INET && family != AF_INET6 {
        return Some(match base {
            "GetTcpStatistics" | "GetUdpStatistics" => ERROR_NOT_SUPPORTED,
            _ => ERROR_INVALID_PARAMETER,
        });
    }
    let bytes = match (base, name.ends_with("Ex")) {
        ("GetIpStatistics", _) => ip_stats(&adapters(), family),
        ("GetTcpStatistics", _) => tcp_stats(),
        ("GetUdpStatistics", _) => vec![0; UDP_STATS],
        ("GetIcmpStatistics", true) => vec![0; ICMP_EX],
        ("GetIcmpStatistics", false) => vec![0; ICMP],
        _ => return None,
    };
    let _ = memory.write_bytes(out, &bytes);
    super::set_error(ctx, 0);
    Some(NO_ERROR)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let count = arg_count(name)?;
    let p = |i: usize| a[i] as u32;
    // (The non-Ex forms: AF_INET. GetIcmpStatistics(NULL) faults on
    // Windows; here it is ERROR_INVALID_PARAMETER as for the others.)
    let family = if count == 2 { p(1) } else { AF_INET };
    statistics(ctx, memory, name, p(0), family)
}

#[cfg(test)]
#[path = "ipstats_tests.rs"]
mod tests;
