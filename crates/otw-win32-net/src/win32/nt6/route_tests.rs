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

/// What Windows printed (`iphlp1614.c`, #1614).
const WINDOWS: &str = include_str!("testdata/iphlp1614-windows.txt");

const A: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
const G: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
const N: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 0);
const B: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 255);
const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
const CARD: u32 = 2;
const LOOP: u32 = 1;

fn qemu() -> CardStatus {
    CardStatus {
        driver: "virtio-net".into(),
        mac: MAC,
        link: true,
        dhcp: true,
        address: Some((A, 24)),
        gateway: Some(G),
        dns: vec![Ipv4Addr::new(10, 0, 2, 3)],
        dhcp_server: Some(G),
        ..CardStatus::default()
    }
}

fn lines(prefix: &str) -> Vec<&'static str> {
    WINDOWS.lines().filter_map(|l| l.strip_prefix(prefix)).collect()
}

fn line(prefix: &str) -> &'static str {
    lines(prefix).first().copied().unwrap_or_else(|| panic!("{prefix} measured"))
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// An address by its role, as the probe prints them.
fn role(a: Ipv4Addr) -> String {
    let o = a.octets();
    if a.is_unspecified() || o[0] == 127 || o[0] >= 224 {
        return a.to_string();
    }
    match a {
        A => "A".into(),
        G => "G".into(),
        N => "N".into(),
        B => "B".into(),
        _ if o[..3] == N.octets()[..3] => format!("N+{}", o[3]),
        _ => "X".into(),
    }
}

fn interface(index: u32) -> &'static str {
    match index {
        0 => "0",
        CARD => "c",
        LOOP => "l",
        _ => "o",
    }
}

/// A SOCKADDR_INET as the probe prints it (` tag=...`).
fn sockaddr_text(tag: &str, s: &[u8]) -> String {
    let family = u16::from_le_bytes([s[0], s[1]]);
    let port = u16::from_be_bytes([s[2], s[3]]);
    match family {
        AF_INET => format!(" {tag}=v4:{}:{port}", role(Ipv4Addr::new(s[4], s[5], s[6], s[7]))),
        AF_INET6 => {
            // By role too: a v4-mapped address's IPv4 part, a link-local
            // address's interface identifier.
            let b = &s[8..24];
            let mapped = b[..10].iter().all(|&x| x == 0) && b[10..12] == [0xFF, 0xFF];
            let iid = b[8..15].iter().any(|&x| x != 0) || b[15] > 1;
            let text = if mapped {
                format!("::ffff:{}", role(Ipv4Addr::new(b[12], b[13], b[14], b[15])))
            } else if b[0] == 0xFE && b[1] & 0xC0 == 0x80 && iid {
                "fe80::iid".to_string()
            } else {
                b.iter().map(|b| format!("{b:02x}")).collect()
            };
            let (scope, flow) = (u32_at(s, 24), u32_at(s, 4));
            let scope = if scope == CARD { format!("c:flow{flow}") } else { format!("?:flow{flow}:scopeval{scope}") };
            format!(" {tag}=v6:{text}:{port}:scope{scope}")
        }
        _ => format!(" {tag}=fam{family}{}", if s.iter().all(|&b| b == 0) { "(zero)" } else { "" }),
    }
}

/// A MIB_IPFORWARD_ROW2 as the probe prints it; the subnet's prefix
/// length as `/P` (the runner's is not OTW's).
fn route_text(r: &[u8]) -> String {
    let luid = u64::from_le_bytes(r[..8].try_into().unwrap());
    let dest = sockaddr_text("dest", &r[12..40]);
    let prefix = if dest.ends_with("v4:N:0") {
        "P".to_string()
    } else if dest.ends_with("v6:::ffff:N:0:scope?:flow0:scopeval0") {
        "P+96".to_string()
    } else {
        r[40].to_string()
    };
    format!(
        "iftype={} if={}{dest}/{prefix}{} site={} valid={:#x} pref={:#x} metric={} proto={} loop={} autoconf={} publish={} immortal={} age_nonzero={} origin={}",
        luid >> 48,
        interface(u32_at(r, 8)),
        sockaddr_text("next", &r[44..72]),
        r[72],
        u32_at(r, 76),
        u32_at(r, 80),
        u32_at(r, 84),
        u32_at(r, 88),
        r[92],
        r[93],
        r[94],
        r[95],
        u8::from(u32_at(r, 96) != 0),
        u32_at(r, 100),
    )
}

/// Windows' line as OTW's is compared: the runner's subnet prefix as
/// `/P`, its other addresses all `X`, and the default route's metric 0
/// (Server 2022's; 2025's is 1).
fn windows_route(text: &str) -> String {
    let mut out = text.replace("v4:N:0/20", "v4:N:0/P").replace("v6:::ffff:N:0:scope?:flow0:scopeval0/116", "v6:::ffff:N:0:scope?:flow0:scopeval0/P+96");
    if out.contains("dest=v4:0.0.0.0:0/0 next=v4:G") || out.contains("/96 next=v6:::ffff:G:") {
        out = out.replace("metric=1 ", "metric=0 ");
    }
    let mut chars = out.chars().peekable();
    let mut normal = String::new();
    while let Some(c) = chars.next() {
        normal.push(c);
        if c == 'X' {
            while chars.peek().is_some_and(char::is_ascii_digit) {
                chars.next();
            }
        }
    }
    normal
}

fn mac_text(m: &[u8], address: Ipv4Addr) -> &'static str {
    let o = address.octets();
    if m.is_empty() {
        "none"
    } else if m.iter().all(|&b| b == 0) {
        "zero"
    } else if m.iter().all(|&b| b == 0xFF) {
        "bcast"
    } else if m[..3] == [1, 0, 0x5E] {
        if m[3..] == [o[1] & 0x7F, o[2], o[3]] { "mcast-of-addr" } else { "mcast-other" }
    } else if m == MAC {
        "ownmac"
    } else {
        "other"
    }
}

/// A MIB_IPNET_ROW2 as the probe prints it, without its reachability
/// time (Windows' changes by the second).
fn neighbour_text(r: &[u8]) -> String {
    let luid = u64::from_le_bytes(r[32..40].try_into().unwrap());
    let len = u32_at(r, 72) as usize;
    format!(
        "iftype={} if={}{} maclen={len} mac={} state={} router={} unreach={} flags={:#04x}",
        luid >> 48,
        interface(u32_at(r, 28)),
        sockaddr_text("addr", &r[..28]),
        mac_text(&r[40..40 + len.min(32)], Ipv4Addr::new(r[4], r[5], r[6], r[7])),
        u32_at(r, 76),
        r[80] & 1,
        r[80] >> 1 & 1,
        r[80],
    )
}

/// The count of the table whose pointer is at 0x100.
fn rows_in(m: &mut Sparse) -> Option<u32> {
    let table = m.read_u64(0x100)? as u32;
    m.read_u32(table)
}

fn without_reach(text: &str) -> &str {
    text.rsplit_once(" reach=").map_or(text, |(head, _)| head)
}

fn setup(name: &str) -> (netcfg::tests::Drive, ApiContext, Sparse) {
    let drive = netcfg::tests::Drive::new(name);
    netcfg::set_test_cards(Some(vec![qemu()]));
    let (ctx, m) = x64();
    (drive, ctx, m)
}

/// The rows and tables are laid out as on Windows, 32- and 64-bit alike
/// (#1614).
#[test]
fn the_rows_are_laid_out_as_on_windows() {
    let sizes = line("sizeof ");
    for (key, value) in [("sockaddr_inet", SOCKADDR_INET), ("fwd", FORWARD_ROW), ("net", NET_ROW)] {
        assert!(sizes.split(' ').any(|f| f == format!("{key}={value}")), "{key}: {sizes}");
    }
    assert_eq!(line("table off "), format!("fwd_rows={TABLE_ROWS} net_rows={TABLE_ROWS}"));
    let route = route_row(&routes(&adapters_of(&[qemu()], &|_| String::new()))[0]);
    for (field, at) in [("InterfaceLuid", 0), ("InterfaceIndex", 8), ("DestinationPrefix", 12), ("DestinationPrefix.PrefixLength", 40), ("NextHop", 44), ("Metric", 84), ("Origin", 100)] {
        assert_eq!(line(&format!("fwd off {field}=")), at.to_string(), "{field}");
    }
    assert_eq!(route.len(), FORWARD_ROW);
    for (field, at) in [("Address", 0), ("InterfaceIndex", 28), ("InterfaceLuid", 32), ("PhysicalAddress", 40), ("PhysicalAddressLength", 72), ("State", 76), ("Flags", 80), ("ReachabilityTime", 84)] {
        assert_eq!(line(&format!("net off {field}=")), at.to_string(), "{field}");
    }
}

/// GetIpForwardTable2 gives the routes Windows gives an interface with an
/// address and a gateway, and the loopback interface's, in Windows' order
/// (the cloud runner's own host routes and other interfaces aside); the
/// default route's metric 0, as on Server 2022 (#1614).
#[test]
fn the_route_table_is_windows_one() {
    let (_drive, ctx, mut m) = setup("route-table");
    assert_eq!(call(&ctx, &mut m, "GetIpForwardTable2", &[2, 0x100]), NO_ERROR);
    let table = m.read_u64(0x100).unwrap() as u32;
    let count = m.read_u32(table).unwrap() as usize;
    let ours: Vec<String> = (0..count).map(|i| route_text(&m.read_bytes(table + 8 + (i * FORWARD_ROW) as u32, FORWARD_ROW).unwrap())).collect();
    let windows: Vec<String> = WINDOWS
        .lines()
        .filter_map(|l| l.strip_prefix("fwd v4["))
        .map(|l| windows_route(l.split_once("] ").unwrap().1))
        .filter(|l| !l.contains("if=o") && !l.contains("dest=v4:X"))
        .collect();
    assert_eq!(ours, windows);
    assert_eq!(call(&ctx, &mut m, "FreeMibTable", &[u64::from(table)]), NO_ERROR);
    // AF_UNSPEC: the same; AF_INET6: none.
    assert_eq!(call(&ctx, &mut m, "GetIpForwardTable2", &[0, 0x100]), NO_ERROR);
    assert_eq!(rows_in(&mut m), Some(count as u32));
    assert_eq!(call(&ctx, &mut m, "GetIpForwardTable2", &[23, 0x100]), NO_ERROR);
    assert_eq!(rows_in(&mut m), Some(0));
    // A family there is none of: the pointer left; no pointer.
    let _ = m.write_u64(0x100, 0x1234);
    assert_eq!(call(&ctx, &mut m, "GetIpForwardTable2", &[99, 0x100]).to_string(), line("fwdtable f99 ret=").split(' ').next().unwrap());
    assert_eq!(m.read_u64(0x100), Some(0x1234));
    assert_eq!(call(&ctx, &mut m, "GetIpForwardTable2", &[2, 0]).to_string(), line("fwdtable null ret="));
}

/// One GetBestRoute2 case: (name, interface LUID, index, source,
/// destination, options, no route pointer, no source pointer).
struct Best {
    name: &'static str,
    luid: Option<u64>,
    index: u32,
    source: Option<Vec<u8>>,
    destination: Option<Vec<u8>>,
    options: u32,
    no_row: bool,
    no_source: bool,
}

fn v4(a: Ipv4Addr, port: u16) -> Vec<u8> {
    let mut s = vec![0u8; SOCKADDR_INET];
    s[..2].copy_from_slice(&AF_INET.to_le_bytes());
    s[2..4].copy_from_slice(&port.to_be_bytes());
    s[4..8].copy_from_slice(&a.octets());
    s
}

fn v6(hex: &str) -> Vec<u8> {
    let mut s = vec![0u8; SOCKADDR_INET];
    s[..2].copy_from_slice(&AF_INET6.to_le_bytes());
    for i in 0..16 {
        s[8 + i] = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
    }
    s
}

fn best_cases(card_luid: u64, loop_luid: u64) -> Vec<Best> {
    let to = |a: [u8; 4]| Some(v4(Ipv4Addr::from(a), 0));
    let case = |name, destination| Best { name, luid: None, index: 0, source: None, destination, options: 0, no_row: false, no_source: false };
    let public = to([8, 8, 8, 8]);
    let mut f99 = v4(Ipv4Addr::new(8, 8, 8, 8), 0);
    f99[0] = 99;
    vec![
        case("public", public.clone()),
        case("loopback", to([127, 0, 0, 1])),
        case("loopback2", to([127, 1, 2, 3])),
        case("own", to(A.octets())),
        case("gateway", to(G.octets())),
        case("subnet", to([10, 0, 2, 254])),
        case("subnetbcast", to(B.octets())),
        case("bcast", to([255; 4])),
        case("mcast", to([224, 0, 0, 1])),
        case("any", to([0; 4])),
        case("v6doc", Some(v6("20010db8000000000000000000000001"))),
        case("v6public", Some(v6("2a000000000000000000000000000001"))),
        case("zerodest", Some(vec![0; SOCKADDR_INET])),
        case("f99", Some(f99)),
        case("nulldest", None),
        Best { no_row: true, ..case("nullrow", public.clone()) },
        Best { no_source: true, ..case("nullsource", public.clone()) },
        Best { index: LOOP, ..case("loopindex", public.clone()) },
        Best { index: CARD, ..case("cardindex", public.clone()) },
        Best { index: 0x7fff_1234, ..case("badindex", public.clone()) },
        Best { luid: Some(card_luid), ..case("cardluid", public.clone()) },
        Best { luid: Some(loop_luid), ..case("loopluid", public.clone()) },
        Best { luid: Some(0x0006_0000_00ff_ffff), ..case("badluid", public.clone()) },
        Best { source: Some(v4(A, 0)), ..case("src_own", public.clone()) },
        Best { source: Some(v4(Ipv4Addr::new(10, 255, 254, 1), 0)), ..case("src_foreign", public.clone()) },
        Best { source: Some(v4(Ipv4Addr::LOCALHOST, 0)), ..case("src_loop", public.clone()) },
        Best { source: Some(vec![0; SOCKADDR_INET]), ..case("src_zero", public.clone()) },
        Best { options: 1, ..case("options1", public.clone()) },
        Best { options: u32::MAX, ..case("options_ff", public.clone()) },
        Best { index: CARD, ..case("loopback_cardindex", to([127, 0, 0, 1])) },
        Best { index: LOOP, ..case("own_loopindex", to(A.octets())) },
        case("public_port", Some(v4(Ipv4Addr::new(8, 8, 8, 8), 80))),
    ]
}

/// GetBestRoute2 picks the route and source address Windows does, and
/// fails as it does: bad arguments with both answers untouched, the rest
/// with both zeroed (#1614). (OTW has no IPv6: an IPv6 destination has no
/// route.)
#[test]
fn the_best_route_is_windows_choice() {
    let (_drive, ctx, mut m) = setup("route-best");
    let list = adapters_of(&[qemu()], &|_| String::new());
    let (card, lo) = (list[0].luid(), list[1].luid());
    for case in best_cases(card, lo) {
        check_best(&ctx, &mut m, &case, WINDOWS, "best ");
    }
}

/// Windows' line of `text` that starts with `prefix`.
fn line_in(text: &'static str, prefix: &str) -> &'static str {
    text.lines().find_map(|l| l.strip_prefix(prefix)).unwrap_or_else(|| panic!("{prefix} measured"))
}

/// GetBestRoute2 of `case` against Windows' lines (`{prefix}{name} ...`
/// of `text`).
fn check_best(ctx: &ApiContext, m: &mut Sparse, case: &Best, text: &'static str, prefix: &str) {
    {
        let line = |key: &str| line_in(text, &format!("{prefix}{key}"));
        let _ = m.write_bytes(0x1000, &[0xCC; FORWARD_ROW]);
        let _ = m.write_bytes(0x1100, &[0xCC; SOCKADDR_INET]);
        if let Some(luid) = case.luid {
            let _ = m.write_u64(0x1200, luid);
        }
        if let Some(source) = &case.source {
            let _ = m.write_bytes(0x1300, source);
        }
        if let Some(destination) = &case.destination {
            let _ = m.write_bytes(0x1400, destination);
        }
        let args = [
            if case.luid.is_some() { 0x1200 } else { 0 },
            u64::from(case.index),
            if case.source.is_some() { 0x1300 } else { 0 },
            if case.destination.is_some() { 0x1400 } else { 0 },
            u64::from(case.options),
            if case.no_row { 0 } else { 0x1000 },
            if case.no_source { 0 } else { 0x1100 },
        ];
        let status = call(ctx, m, "GetBestRoute2", &args);
        let row = m.read_bytes(0x1000, FORWARD_ROW).unwrap();
        let source = m.read_bytes(0x1100, SOCKADDR_INET).unwrap();
        let name = case.name;
        let head = format!("ret={status} row_touched={} source_touched={}", u8::from(row[0] != 0xCC || row[8] != 0xCC), u8::from(source[0] != 0xCC));
        assert_eq!(head, format!("ret={}", line(&format!("{name} ret="))), "{name}");
        if status == NO_ERROR || row[8] != 0xCC {
            assert_eq!(route_text(&row), windows_route(line(&format!("{name} row "))), "{name}: the route");
            // (A v4-mapped multicast group's source was another
            // interface's address on the runner: OTW's is its card's.)
            if name != "mapped_mcast" {
                assert_eq!(sockaddr_text("source", &source), format!(" source={}", line(&format!("{name} source="))), "{name}: the source");
            }
        }
    }
}

/// GetBestRoute2 of a v4-mapped IPv6 destination is the IPv4 route made
/// IPv6, through whichever interface is named, from an IPv4 or v4-mapped
/// source (another IPv6 one: ERROR_INVALID_PARAMETER); `::` has none
/// (ERROR_NOT_FOUND), nor a v4-compatible address (#1644). OTW's IPv6
/// table is empty: it has no IPv6 addresses (Windows' has the loopback
/// interface's and the card's link-local routes).
#[test]
fn v4_mapped_destinations_take_the_ipv4_route_made_ipv6() {
    const R6: &str = include_str!("testdata/iphlp1642-windows.txt");
    let (_drive, ctx, mut m) = setup("route-mapped");
    let mapped = |a: Ipv4Addr| Some(v6(&format!("00000000000000000000ffff{:08x}", u32::from(a))));
    let case = |name, destination| Best { name, luid: None, index: 0, source: None, destination, options: 0, no_row: false, no_source: false };
    let public = mapped(Ipv4Addr::new(8, 8, 8, 8));
    let mut port = public.clone().unwrap();
    port[2..4].copy_from_slice(&443u16.to_be_bytes());
    let cases = [
        case("mapped_loopback", mapped(Ipv4Addr::LOCALHOST)),
        case("mapped_own", mapped(A)),
        case("mapped_gateway", mapped(G)),
        case("mapped_bcast", mapped(Ipv4Addr::BROADCAST)),
        case("mapped_mcast", mapped(Ipv4Addr::new(224, 0, 0, 1))),
        case("mapped_any", mapped(Ipv4Addr::UNSPECIFIED)),
        case("mapped_port", Some(port)),
        Best { index: CARD, ..case("mapped_cardindex", public.clone()) },
        Best { index: LOOP, ..case("mapped_loopindex", public.clone()) },
        Best { source: mapped(A), ..case("mapped_src_mapped_own", public.clone()) },
        Best { source: Some(v4(A, 0)), ..case("mapped_src_v4_own", public.clone()) },
        Best { source: Some(v6("00000000000000000000000000000001")), ..case("mapped_src_v6loop", public.clone()) },
        case("compat", Some(v6("00000000000000000000000008080808"))),
        case("unspecified", Some(v6("00000000000000000000000000000000"))),
    ];
    for case in &cases {
        check_best(&ctx, &mut m, case, R6, "best r6 ");
    }
    // The IPv6 table: none of Windows' rows, which are all of IPv6
    // addresses (the loopback one's and the cards' link-local ones).
    assert!(R6.lines().filter(|l| l.starts_with("fwd6[")).all(|l| l.contains("dest=v6:0000") || l.contains("dest=v6:fe80") || l.contains("dest=v6:ff00")));
    assert_eq!(call(&ctx, &mut m, "GetIpForwardTable2", &[23, 0x100]), NO_ERROR);
    assert_eq!(rows_in(&mut m), Some(0));
}

/// GetIpNetTable2 lists the permanent neighbours Windows lists for an
/// interface with an address and the loopback interface (#1614).
#[test]
fn the_neighbour_table_is_windows_one() {
    let (_drive, ctx, mut m) = setup("route-neighbours");
    assert_eq!(call(&ctx, &mut m, "GetIpNetTable2", &[2, 0x100]), NO_ERROR);
    let table = m.read_u64(0x100).unwrap() as u32;
    let count = m.read_u32(table).unwrap() as usize;
    let ours: Vec<String> = (0..count).map(|i| neighbour_text(&m.read_bytes(table + 8 + (i * NET_ROW) as u32, NET_ROW).unwrap())).collect();
    // Windows' permanent entries of the card and the loopback interface
    // for addresses not of the runner's own network (those the probe's
    // own lookups made aside).
    let windows: Vec<String> = lines("net fresh[")
        .into_iter()
        .map(|l| without_reach(l.split_once("] ").unwrap().1).to_string())
        .filter(|l| l.contains("state=6") && !l.contains("if=o") && !l.contains(":G:") && !l.contains(":A:") && !l.contains(":N+"))
        .collect();
    assert_eq!(ours, windows);
    assert_eq!(call(&ctx, &mut m, "GetIpNetTable2", &[23, 0x100]), NO_ERROR);
    assert_eq!(rows_in(&mut m), Some(0));
    assert_eq!(call(&ctx, &mut m, "GetIpNetTable2", &[99, 0x100]).to_string(), line("nettable f99 ret=").split(' ').next().unwrap());
    assert_eq!(call(&ctx, &mut m, "GetIpNetTable2", &[2, 0]).to_string(), line("nettable null ret="));
}

/// (name, address, interface index, LUID instead of index).
fn entry_cases() -> Vec<(&'static str, Vec<u8>, u32, bool)> {
    let at = |a: [u8; 4]| v4(Ipv4Addr::from(a), 0);
    let mut f99 = at(G.octets());
    f99[0] = 99;
    vec![
        ("gateway_badindex", at(G.octets()), 0x7fff_1234, false),
        ("mcast22", at([224, 0, 0, 22]), CARD, false),
        ("mcast1", at([224, 0, 0, 1]), CARD, false),
        ("mcastssdp", at([239, 255, 255, 250]), CARD, false),
        ("bcast", at([255; 4]), CARD, false),
        ("subnetbcast", at(B.octets()), CARD, false),
        ("loopback", at([127, 0, 0, 1]), LOOP, false),
        ("v6loop", v6("00000000000000000000000000000001"), LOOP, false),
        ("zero", vec![0; SOCKADDR_INET], CARD, false),
        ("f99", f99, CARD, false),
        // ResolveIpNetEntry2's.
        ("gateway_loopindex", at(G.octets()), LOOP, false),
        ("public", at([8, 8, 8, 8]), CARD, false),
        ("public_neither", at([8, 8, 8, 8]), 0, false),
        ("loopback_card", at([127, 0, 0, 1]), CARD, false),
        ("own", at(A.octets()), CARD, false),
    ]
}

/// GetIpNetEntry2 and ResolveIpNetEntry2 answer as Windows does for the
/// neighbours OTW knows without asking the network: the broadcast and
/// multicast addresses, the card's own address, anything on the loopback
/// interface; and fail as it does (#1614). (A neighbour that must be
/// asked, the gateway, is #1641.)
#[test]
fn neighbours_are_looked_up_as_on_windows() {
    let (_drive, ctx, mut m) = setup("route-entry");
    let list = adapters_of(&[qemu()], &|_| String::new());
    for (function, tag) in [("GetIpNetEntry2", "getnet"), ("ResolveIpNetEntry2", "resolve")] {
        for (name, address, index, by_luid) in entry_cases() {
            // Entries the probe's own lookups had made on Windows by then.
            if tag == "getnet" && matches!(name, "public" | "gateway_loopindex" | "own") {
                continue;
            }
            let Some(windows) = lines(&format!("{tag} {name} ret=")).first().copied() else { continue };
            let mut row = vec![0u8; NET_ROW];
            row[..SOCKADDR_INET].copy_from_slice(&address);
            if by_luid {
                let luid = list.iter().find(|a| a.index == index).unwrap().luid();
                row[32..40].copy_from_slice(&luid.to_le_bytes());
            } else {
                row[28..32].copy_from_slice(&index.to_le_bytes());
            }
            let _ = m.write_bytes(0x1000, &row);
            let status = call(&ctx, &mut m, function, &[0x1000, 0]);
            assert_eq!(status.to_string(), windows.split(' ').next().unwrap(), "{tag} {name}");
            let ours = neighbour_text(&m.read_bytes(0x1000, NET_ROW).unwrap());
            assert_eq!(ours, windows_route(without_reach(line(&format!("{tag} {name} row ")))), "{tag} {name}: the row");
        }
        assert_eq!(call(&ctx, &mut m, function, &[0, 0]).to_string(), line(&format!("{tag} null ret=")), "{tag} null");
    }
}

/// The thread is in the default compartment, 1, and stays there: setting
/// 0 or 1 succeeds, another id is ERROR_NOT_FOUND; both set the last
/// error to 0 (#1614).
#[test]
fn the_thread_is_in_the_default_compartment() {
    let (ctx, mut m) = x64();
    ctx.shared.borrow_mut().last_error = 1234;
    let id = call(&ctx, &mut m, "GetCurrentThreadCompartmentId", &[]);
    assert_eq!(format!("{id} lasterr={}", last_error(&ctx)), line("cid get="));
    assert_eq!(call(&ctx, &mut m, "GetDefaultCompartmentId", &[]).to_string(), line("cid default="));
    for value in [1u64, 0, 2, 0xFFFF, 0xFFFF_FFFF] {
        ctx.shared.borrow_mut().last_error = 1234;
        let status = call(&ctx, &mut m, "SetCurrentThreadCompartmentId", &[value]);
        let error = last_error(&ctx);
        let current = call(&ctx, &mut m, "GetCurrentThreadCompartmentId", &[]);
        assert_eq!(format!("ret={status:#010x} lasterr={error} get={current}"), line(&format!("cid set({value}) ")), "{value}");
    }
}

/// A 32-bit program gets the same rows (#1614).
#[test]
fn programs_of_32_bits_get_routes() {
    let _drive = netcfg::tests::Drive::new("route32");
    netcfg::set_test_cards(Some(vec![qemu()]));
    let (ctx, mut m) = x86();
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetIpForwardTable2", &[2, 0x100]), NO_ERROR);
    let table = m.read_u32(0x100).unwrap();
    assert_eq!(m.read_u32(table), Some(11));
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "FreeMibTable", &[table]), NO_ERROR);
    let _ = m.write_bytes(0x400, &v4(Ipv4Addr::new(8, 8, 8, 8), 0));
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetBestRoute2", &[0, 0, 0, 0x400, 0, 0x500, 0x600]), NO_ERROR);
    assert_eq!(m.read_bytes(0x500 + 48, 4).unwrap(), G.octets(), "the next hop");
    assert_eq!(m.read_bytes(0x600 + 4, 4).unwrap(), A.octets(), "the source");
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetCurrentThreadCompartmentId", &[]), 1);
}
