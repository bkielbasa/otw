#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

use super::super::net::adapters_of;
use super::super::testing::{call, call32, last_error, x64, x86, Sparse};
use super::*;
use crate::platform::netcard::CardStatus;
use crate::win32::netcfg;

/// What Windows printed (`iphlp1614.c r1642`, #1642).
const WINDOWS: &str = include_str!("testdata/iphlp1642-windows.txt");

fn line(prefix: &str) -> &'static str {
    WINDOWS.lines().find_map(|l| l.strip_prefix(prefix)).unwrap_or_else(|| panic!("{prefix} measured"))
}

fn card() -> CardStatus {
    CardStatus {
        driver: "virtio-net".into(),
        mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56],
        link: true,
        dhcp: true,
        address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)),
        gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
        received: 700,
        sent: 300,
        ..CardStatus::default()
    }
}

fn setup(name: &str) -> (netcfg::tests::Drive, ApiContext, Sparse) {
    let drive = netcfg::tests::Drive::new(name);
    netcfg::set_test_cards(Some(vec![card()]));
    let (ctx, m) = x64();
    (drive, ctx, m)
}

/// A field of Windows' line: `key=value`.
fn field<'a>(text: &'a str, key: &str) -> &'a str {
    text.split(' ').find_map(|f| f.strip_prefix(&format!("{key}="))).unwrap_or_else(|| panic!("{key} in {text}"))
}

/// The structures are Windows' sizes, 32- and 64-bit alike (#1642).
#[test]
fn the_structures_are_windows_sizes() {
    for prefix in ["stat sizeof ", "x86 stat sizeof "] {
        let sizes = line(prefix);
        for (key, size) in [("ipstats", IP_STATS), ("tcpstats", TCP_STATS), ("udpstats", UDP_STATS), ("icmp", ICMP), ("icmp_ex", ICMP_EX)] {
            assert_eq!(field(sizes, key), size.to_string(), "{prefix}{key}");
        }
    }
    assert_eq!(ip_stats(&[], AF_INET).len(), IP_STATS);
    assert_eq!(tcp_stats().len(), TCP_STATS);
}

/// Each call answers what Windows answered for the family, a NULL
/// structure and the non-Ex forms; a failure leaves the structure, the
/// bytes past it and the last error alone, success sets the last error to
/// 0 and writes no further than the structure (#1642).
#[test]
fn the_calls_answer_and_fail_as_on_windows() {
    let (_drive, ctx, mut m) = setup("ipstats-calls");
    let mut seen = 0;
    for text in WINDOWS.lines().filter_map(|l| l.strip_prefix("stat Get")) {
        let Some((head, rest)) = text.split_once(" ret=") else { continue };
        let words: Vec<&str> = head.split(' ').collect();
        let name = format!("Get{}", words[0]);
        let null = words.contains(&"null");
        let family: u64 = words.last().unwrap().strip_prefix("fam").unwrap().parse().unwrap();
        let size = match name.trim_end_matches("Ex") {
            "GetIpStatistics" => IP_STATS,
            "GetTcpStatistics" => TCP_STATS,
            "GetUdpStatistics" => UDP_STATS,
            _ if name.ends_with("Ex") => ICMP_EX,
            _ => ICMP,
        };
        let out = if null { 0 } else { 0x1000 };
        let _ = m.write_bytes(0x1000, &vec![0xCC; size + 64]);
        ctx.shared.borrow_mut().last_error = 0xBEEF;
        let args: Vec<u64> = if name.ends_with("Ex") { vec![out, family] } else { vec![out] };
        let ret = call(&ctx, &mut m, &name, &args);
        let bytes = m.read_bytes(0x1000, size + 64).unwrap();
        let ours = format!(
            "ret={ret} lasterr={:#x} touched={} past={}",
            last_error(&ctx),
            u8::from(bytes[..size].iter().any(|&b| b != 0xCC)),
            u8::from(bytes[size..].iter().any(|&b| b != 0xCC))
        );
        assert_eq!(ours, format!("ret={rest}"), "{name} {head}");
        seen += 1;
    }
    assert!(seen >= 30, "{seen} calls replayed");
    // GetIcmpStatistics(NULL) faults on Windows: here it fails as the
    // others do.
    assert_eq!(call(&ctx, &mut m, "GetIcmpStatistics", &[0]), ERROR_INVALID_PARAMETER);
}

/// The settings are Windows' (IP's forwarding, TTL and reassembly
/// timeout; TCP's retransmission algorithm, its bounds and the connection
/// limit), for either family; the counters Windows showed 0 are 0 (#1642).
#[test]
fn the_settings_are_windows_and_the_counters_ours() {
    let (_drive, ctx, mut m) = setup("ipstats-settings");
    for (name, fam) in [("GetIpStatisticsEx", 2), ("GetIpStatisticsEx", 23), ("GetTcpStatisticsEx", 2), ("GetTcpStatisticsEx", 23), ("GetUdpStatisticsEx", 2), ("GetIcmpStatisticsEx", 2), ("GetIpStatistics", 0), ("GetTcpStatistics", 0), ("GetIcmpStatistics", 0)] {
        let measured = line(&format!("stat {name} fam{fam} ["));
        let measured = format!("[{measured}");
        let args: Vec<u64> = if name.ends_with("Ex") { vec![0x1000, fam] } else { vec![0x1000] };
        assert_eq!(call(&ctx, &mut m, name, &args), NO_ERROR, "{name}");
        for entry in measured.split(' ') {
            let (index, value) = entry.trim_start_matches('[').split_once("]=").unwrap();
            let index: u32 = index.parse().unwrap();
            let ours = m.read_u32(0x1000 + 4 * index).unwrap();
            // IP's dwNumIf, dwNumAddr and dwNumRoutes are the runner's.
            if name.starts_with("GetIpStatistics") && index >= 20 {
                continue;
            }
            match value {
                "+" => {}
                "0" => assert_eq!(ours, 0, "{name} fam{fam} [{index}]"),
                value => assert_eq!(ours.to_string(), value, "{name} fam{fam} [{index}]"),
            }
        }
    }
}

/// IP's counts are OTW's interfaces (GetIpInterfaceTable's, as Windows'
/// dwNumIf was), their unicast addresses and the routes but the
/// multicast ones; the cards' frames are the datagrams received, delivered
/// and sent. OTW has no IPv6: its counts are 0 (#1642).
#[test]
fn the_counts_are_otws_interfaces_addresses_routes_and_frames() {
    let list = adapters_of(&[card()], &|_| String::new());
    let d: Vec<u32> = ip_stats(&list, AF_INET).chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    assert_eq!((d[20], d[21]), (2, 2), "the card and the loopback interface, with an address each");
    let routes = super::super::route::routes(&list);
    assert_eq!(d[22] as usize, routes.len() - 2, "all but the two 224.0.0.0/4 routes");
    assert_eq!((d[2], d[8], d[9]), (700, 700, 300));
    let windows = line("stat counts fam2 ");
    assert_eq!(field(windows, "numif"), field(windows, "ipif"), "Windows' dwNumIf is its IP interfaces");
    let v6: Vec<u32> = ip_stats(&list, AF_INET6).chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    assert_eq!((v6[0], v6[1], v6[13]), (2, 128, 60));
    assert!(v6.iter().enumerate().all(|(i, &v)| matches!(i, 0 | 1 | 13) || v == 0), "{v6:?}");
}

/// A 32-bit program's calls take their arguments from its stack (#1642).
#[test]
fn programs_of_32_bits_get_statistics() {
    let _drive = netcfg::tests::Drive::new("ipstats-32");
    netcfg::set_test_cards(Some(vec![card()]));
    let (ctx, mut m) = x86();
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetTcpStatisticsEx", &[0x1000, 2]), NO_ERROR);
    assert_eq!(m.read_u32(0x1000), Some(4));
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetUdpStatisticsEx", &[0x1000, 99]), ERROR_NOT_SUPPORTED);
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetIpStatistics", &[0x2000]), NO_ERROR);
    assert_eq!(m.read_u32(0x2004), Some(128));
}
