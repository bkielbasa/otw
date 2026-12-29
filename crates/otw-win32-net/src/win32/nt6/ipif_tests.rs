#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

use super::super::net::adapters_of;
use super::super::testing::{call, call32, x64, x86, Sparse};
use super::*;
use crate::platform::netcard::CardStatus;
use crate::win32::netcfg;

/// What Windows printed (`ipif1569.c`, #1569).
const WINDOWS: &str = include_str!("testdata/ipif1569-windows.txt");

/// The line starting `prefix`, its `key=value` fields.
fn fields(prefix: &str) -> Vec<(String, String)> {
    let line = WINDOWS.lines().find(|l| l.starts_with(prefix) && !l[prefix.len()..].starts_with("zones=")).unwrap_or_else(|| panic!("{prefix} measured"));
    line[prefix.len()..].split_whitespace().filter_map(|f| f.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn field(prefix: &str, key: &str) -> String {
    fields(prefix).into_iter().find(|(k, _)| k == key).unwrap_or_else(|| panic!("{prefix} {key}")).1
}

fn qemu() -> CardStatus {
    CardStatus {
        driver: "virtio-net".into(),
        mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56],
        link: true,
        dhcp: true,
        address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)),
        gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
        dns: vec![Ipv4Addr::new(10, 0, 2, 3)],
        dhcp_server: Some(Ipv4Addr::new(10, 0, 2, 2)),
        ..CardStatus::default()
    }
}

fn u32_at(row: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(row[at..at + 4].try_into().unwrap())
}

/// A row's fields as the probe names and prints them.
fn shape(row: &[u8]) -> Vec<(&'static str, u64)> {
    let b = |at: usize| u64::from(row[at]);
    let d = |at: usize| u64::from(u32_at(row, at));
    let luid = u64::from_le_bytes(row[8..16].try_into().unwrap());
    vec![
        ("family", u64::from(u16::from_le_bytes([row[0], row[1]]))),
        ("iftype", luid >> 48),
        ("loopback", u64::from(luid >> 48 == 24)),
        ("maxreasm", d(20)),
        ("ident_nonzero", u64::from(row[24..32].iter().any(|&x| x != 0))),
        ("minra", d(32)),
        ("maxra", d(36)),
        ("adv", b(40)),
        ("fwd", b(41)),
        ("weaksend", b(42)),
        ("weakrecv", b(43)),
        ("automet", b(44)),
        ("nud", b(45)),
        ("managed", b(46)),
        ("otherstateful", b(47)),
        ("advdefault", b(48)),
        ("rdb", d(52)),
        ("dad", d(56)),
        ("basereach", d(60)),
        ("retrans", d(64)),
        ("pmtutimeout", d(68)),
        ("llbehavior", d(72)),
        ("lltimeout", d(76)),
        ("zones_nonzero", (0..16).filter(|i| u32_at(row, 80 + 4 * i) != 0).map(|i| 1u64 << i).sum()),
        ("site", d(144)),
        ("metric", d(148)),
        ("mtu", d(152)),
        ("connected", b(156)),
        ("wake", b(157)),
        ("nd", b(158)),
        ("rd", b(159)),
        ("txoff", b(164)),
        ("rxoff", b(165)),
        ("nodefault", b(166)),
    ]
}

fn parse(value: &str) -> u64 {
    value.strip_prefix("0x").map_or_else(|| value.parse().unwrap(), |hex| u64::from_str_radix(hex, 16).unwrap())
}

/// The fields of the layout are where Windows has them, 32- and 64-bit
/// alike: the row 168 bytes, the table's rows from offset 8; the
/// unicast address row 80 (#1569).
#[test]
fn the_rows_are_laid_out_as_on_windows() {
    assert_eq!(field("sizeof", "row"), IP_INTERFACE_ROW.to_string());
    assert_eq!(field("unicast sizeof", "row"), UNICAST_ROW.to_string());
    assert_eq!(field("unicast sizeof", "table_to_row0"), TABLE_ROWS.to_string());
    for (key, at) in [("off_luid", 32), ("off_index", 40), ("off_prefixorigin", 44), ("off_prefixlen", 60), ("off_dad", 64)] {
        assert_eq!(field("unicast sizeof", key), at.to_string(), "{key}");
    }
    let offsets: Vec<(String, usize)> = WINDOWS
        .lines()
        .filter_map(|l| l.strip_prefix("off "))
        .map(|l| l.split_once('=').unwrap())
        .map(|(k, v)| (k.to_string(), v.parse().unwrap()))
        .collect();
    let ours = [
        ("Family", 0), ("InterfaceLuid", 8), ("InterfaceIndex", 16), ("MaxReassemblySize", 20), ("InterfaceIdentifier", 24),
        ("AdvertisingEnabled", 40), ("UseAutomaticMetric", 44), ("RouterDiscoveryBehavior", 52), ("DadTransmits", 56),
        ("BaseReachableTime", 60), ("LinkLocalAddressTimeout", 76), ("ZoneIndices", 80), ("SitePrefixLength", 144),
        ("Metric", 148), ("NlMtu", 152), ("Connected", 156), ("SupportsRouterDiscovery", 159), ("ReachableTime", 160),
        ("TransmitOffload", 164), ("DisableDefaultRoutes", 166),
    ];
    for (name, at) in ours {
        assert_eq!(offsets.iter().find(|(k, _)| k == name).map(|(_, v)| *v), Some(at), "{name}");
    }
}

/// An interface's row has Windows' constants: the loopback's NlMtu
/// 0xFFFFFFFF, a card's 1500, both connected, an automatic metric (#1569).
#[test]
fn the_rows_are_windows_rows() {
    let list = adapters_of(&[qemu()], &|_| String::new());
    let card = ip_interface_row(&list[0]);
    let loopback = ip_interface_row(&list[1]);
    for (row, prefix) in [(&card, "row card family"), (&loopback, "row loopback family")] {
        let windows = fields(&prefix[..prefix.len() - "family".len()]);
        for (key, value) in shape(row) {
            // The metric is the one GetAdaptersAddresses gives (Ipv4Metric
            // 25 for a gigabit card; the runner's is faster: 5).
            if key == "metric" && prefix.contains("card") {
                assert_eq!(value, 25);
                continue;
            }
            let measured = windows.iter().find(|(k, _)| k == key).unwrap_or_else(|| panic!("{key} measured"));
            assert_eq!(value, parse(&measured.1), "{prefix}: {key}");
        }
    }
    // The zones: the interface's index for the narrow scopes, 1 for the
    // wider ones, none for the global one.
    for (row, prefix, index) in [(&card, "row card zones=", 2u32), (&loopback, "row loopback zones=", 1)] {
        let line = WINDOWS.lines().find_map(|l| l.strip_prefix(prefix)).unwrap();
        for (scope, zone) in line.split(',').enumerate() {
            let want = if zone == "i" { index } else { zone.parse().unwrap() };
            assert_eq!(u32_at(row, 80 + 4 * scope), want, "{prefix} {scope}");
        }
    }
    assert_eq!(u32_at(&card, 16), 2);
    assert_eq!(u64::from_le_bytes(card[8..16].try_into().unwrap()), list[0].luid());
    // A card without a link is not connected.
    let down = adapters_of(&[CardStatus { link: false, ..qemu() }], &|_| String::new());
    assert_eq!(ip_interface_row(&down[0])[156], 0);
}

/// InitializeIpInterfaceEntry leaves the row Windows does: all 0xFF but
/// the family, identifiers, three times and the MTU (#1569).
#[test]
fn an_initialized_row_is_windows_one() {
    let hex: String = WINDOWS.lines().find_map(|l| l.strip_prefix("init ")).filter(|l| !l.contains('=')).unwrap().replace(' ', "");
    let windows: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
    assert_eq!(initialized_row(), windows);
    let (ctx, mut m): (ApiContext, Sparse) = x64();
    let _ = m.write_bytes(0x1000, &[0xAB; IP_INTERFACE_ROW]);
    call(&ctx, &mut m, "InitializeIpInterfaceEntry", &[0x1000]);
    assert_eq!(m.read_bytes(0x1000, IP_INTERFACE_ROW).unwrap(), windows);
}

fn measured_error(prefix: &str) -> u64 {
    parse(&field(prefix, "ret"))
}

/// GetIpInterfaceTable for each family, the errors Windows gives, and
/// FreeMibTable of the table (#1569).
#[test]
fn programs_get_the_interface_table() {
    let _drive = netcfg::tests::Drive::new("ipif");
    netcfg::set_test_cards(Some(vec![qemu()]));
    let (ctx, mut m): (ApiContext, Sparse) = x64();
    for family in [0u64, 2] {
        let _ = m.write_u64(0x100, 0);
        assert_eq!(call(&ctx, &mut m, "GetIpInterfaceTable", &[family, 0x100]), NO_ERROR);
        let table = m.read_u64(0x100).unwrap() as u32;
        assert_ne!(table, 0, "the pointer is written");
        assert_eq!(m.read_u32(table), Some(2));
        let first = table + TABLE_ROWS as u32;
        let second = first + IP_INTERFACE_ROW as u32;
        assert_eq!(m.read_u32(first + 16), Some(1), "the loopback interface first");
        assert_eq!(m.read_u32(first + 152), Some(u32::MAX));
        assert_eq!(m.read_u32(second + 16), Some(2));
        assert_eq!(m.read_u32(second + 152), Some(1500));
        assert_eq!(m.read_u32(second).unwrap() & 0xFFFF, 2, "AF_INET");
        assert_eq!(call(&ctx, &mut m, "FreeMibTable", &[table as u64]), NO_ERROR);
    }
    // No IPv6: an empty table.
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceTable", &[23, 0x100]), NO_ERROR);
    let table = m.read_u64(0x100).unwrap() as u32;
    assert_eq!(m.read_u32(table), Some(0));
    // A family there is none of, no pointer: the pointer left alone.
    let _ = m.write_u64(0x100, 0x1234);
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceTable", &[99, 0x100]), measured_error("table family99"));
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceTable", &[1, 0x100]), measured_error("table family1"));
    assert_eq!(m.read_u64(0x100), Some(0x1234));
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceTable", &[0, 0]), measured_error("table null"));
    assert_eq!(measured_error("table null"), ERROR_INVALID_PARAMETER);
    assert_eq!(call(&ctx, &mut m, "GetUnicastIpAddressTable", &[0, 0]), measured_error("GetUnicastIpAddressTable null"));
    assert_eq!(call(&ctx, &mut m, "GetUnicastIpAddressTable", &[99, 0x100]), measured_error("GetUnicastIpAddressTable family99"));
}

/// GetIpInterfaceEntry by LUID or index, and Windows' errors (#1569).
#[test]
fn programs_get_an_interface_entry() {
    let _drive = netcfg::tests::Drive::new("ipif-entry");
    netcfg::set_test_cards(Some(vec![qemu()]));
    let (ctx, mut m): (ApiContext, Sparse) = x64();
    let list = adapters_of(&[qemu()], &|_| String::new());
    let set = |m: &mut Sparse, family: u16, luid: u64, index: u32| {
        let _ = m.write_bytes(0x2000, &initialized_row());
        let _ = m.write_bytes(0x2000, &family.to_le_bytes());
        let _ = m.write_u64(0x2008, luid);
        let _ = m.write_u32(0x2010, index);
    };
    set(&mut m, 2, list[0].luid(), 0);
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceEntry", &[0x2000]), measured_error("entry v4loop luid"));
    assert_eq!(m.read_bytes(0x2000, IP_INTERFACE_ROW).unwrap(), ip_interface_row(&list[0]));
    set(&mut m, 2, 0, 1);
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceEntry", &[0x2000]), measured_error("entry v4loop index"));
    assert_eq!(m.read_bytes(0x2000, IP_INTERFACE_ROW).unwrap(), ip_interface_row(&list[1]));
    set(&mut m, 0, list[0].luid(), 0);
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceEntry", &[0x2000]), measured_error("entry v4loop unspec"));
    set(&mut m, 99, list[0].luid(), 0);
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceEntry", &[0x2000]), measured_error("entry v4loop family99"));
    set(&mut m, 2, 0, 0x7fff_1234);
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceEntry", &[0x2000]), measured_error("entry v4loop badindex"));
    set(&mut m, 2, 0, 0);
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceEntry", &[0x2000]), measured_error("entry v4loop neither"));
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceEntry", &[0]), measured_error("entry null"));
    // OTW has no IPv6 interface.
    set(&mut m, 23, 0, 1);
    assert_eq!(call(&ctx, &mut m, "GetIpInterfaceEntry", &[0x2000]), ERROR_FILE_NOT_FOUND);
}

/// The unicast addresses: each adapter's IPv4 address with its prefix
/// and the origins GetAdaptersAddresses gives (#1569).
#[test]
fn programs_get_the_unicast_addresses() {
    let _drive = netcfg::tests::Drive::new("ipif-unicast");
    netcfg::set_test_cards(Some(vec![qemu()]));
    let (ctx, mut m): (ApiContext, Sparse) = x64();
    assert_eq!(call(&ctx, &mut m, "GetUnicastIpAddressTable", &[2, 0x100]), NO_ERROR);
    let table = m.read_u64(0x100).unwrap() as u32;
    assert_eq!(m.read_u32(table), Some(2));
    let first = table + TABLE_ROWS as u32;
    let second = first + UNICAST_ROW as u32;
    assert_eq!(m.read_bytes(first + 4, 4).unwrap(), [127, 0, 0, 1]);
    assert_eq!(m.read_u32(first + 40), Some(1));
    assert_eq!(m.read_bytes(second + 4, 4).unwrap(), [10, 0, 2, 15]);
    assert_eq!(m.read_u32(second + 40), Some(2));
    assert_eq!(m.read_bytes(second + 60, 1).unwrap(), [24]);
    assert_eq!(m.read_u32(second + 44), Some(3), "IpPrefixOriginDhcp");
    assert_eq!(call(&ctx, &mut m, "FreeMibTable", &[table as u64]), NO_ERROR);
    assert_eq!(call(&ctx, &mut m, "GetUnicastIpAddressTable", &[23, 0x100]), NO_ERROR);
    let table = m.read_u64(0x100).unwrap() as u32;
    assert_eq!(m.read_u32(table), Some(0));
}

/// The anycast addresses: a table of none for each family, and the
/// errors of the others (#2840; Windows Server 2025 and 2022, x64 and x86
/// alike, `uia2839.c`). DBeaver's Java asks for them with the interfaces.
#[test]
fn programs_get_an_empty_table_of_anycast_addresses() {
    let _drive = netcfg::tests::Drive::new("ipif-anycast");
    netcfg::set_test_cards(Some(vec![qemu()]));
    let (ctx, mut m): (ApiContext, Sparse) = x64();
    for family in [0u64, 2, 23] {
        let _ = m.write_u64(0x100, 0x1234);
        assert_eq!(call(&ctx, &mut m, "GetAnycastIpAddressTable", &[family, 0x100]), NO_ERROR);
        let table = m.read_u64(0x100).unwrap();
        assert!(table != 0x1234 && table != 0, "a table all the same");
        assert_eq!(m.read_u32(table as u32), Some(0));
        assert_eq!(call(&ctx, &mut m, "FreeMibTable", &[table]), NO_ERROR);
    }
    let _ = m.write_u64(0x100, 0x1234);
    for args in [[99u64, 0x100], [1, 0x100], [0, 0], [99, 0]] {
        assert_eq!(call(&ctx, &mut m, "GetAnycastIpAddressTable", &args), ERROR_INVALID_PARAMETER);
    }
    assert_eq!(m.read_u64(0x100), Some(0x1234), "the pointer is left alone");
    let (ctx, mut m) = x86();
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetAnycastIpAddressTable", &[0, 0x100]), NO_ERROR);
    let table = m.read_u32(0x100).unwrap();
    assert_ne!(table, 0);
    assert_eq!(m.read_u32(table), Some(0));
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetAnycastIpAddressTable", &[99, 0x100]), ERROR_INVALID_PARAMETER);
}

/// As `mask2840.c` printed on Windows (run 52590436634).
#[test]
fn a_netmask_is_made_of_its_length_and_back() {
    type Call<'a> = &'a mut dyn FnMut(&str, [u32; 2]) -> (u64, [u8; 4]);
    let check = |call: Call| {
        for (length, mask) in [(0, 0u32), (1, 0x8000_0000), (9, 0xFF80_0000), (24, 0xFFFF_FF00), (31, 0xFFFF_FFFE), (32, 0xFFFF_FFFF)] {
            assert_eq!(call("ConvertLengthToIpv4Mask", [length, 0x100]), (NO_ERROR, mask.to_be_bytes()), "{length}");
            let argument = u32::from_le_bytes(mask.to_be_bytes());
            assert_eq!(call("ConvertIpv4MaskToLength", [argument, 0x100]), (NO_ERROR, [length as u8, 0xAB, 0xAB, 0xAB]), "{mask:08x}");
        }
        for length in [33, 34, 255, 256, 0x8000_0000, u32::MAX] {
            assert_eq!(call("ConvertLengthToIpv4Mask", [length, 0x100]), (ERROR_INVALID_PARAMETER, [0xFF; 4]), "{length}");
        }
        for mask in [[0xFF, 0, 0xFF, 0], [0, 0, 0, 1]] {
            assert_eq!(call("ConvertIpv4MaskToLength", [u32::from_le_bytes(mask), 0x100]), (ERROR_INVALID_PARAMETER, [0xAB; 4]), "{mask:?}");
        }
    };
    let (ctx, mut m) = x64();
    check(&mut |name, args| {
        let _ = m.write_u32(0x100, 0xABAB_ABAB);
        let ret = call(&ctx, &mut m, name, &args.map(u64::from));
        (ret, m.read_u32(0x100).unwrap().to_le_bytes())
    });
    let (ctx, mut m) = x86();
    check(&mut |name, args| {
        let _ = m.write_u32(0x100, 0xABAB_ABAB);
        let ret = call32(&ctx, &mut m, "IPHLPAPI.dll", name, &args);
        (ret, m.read_u32(0x100).unwrap().to_le_bytes())
    });
}

/// A 32-bit program reaches them too (its import of GetIpInterfaceTable
/// ended Firefox's 32-bit process), with the same row layout (#1569).
#[test]
fn programs_of_32_bits_get_the_interface_table() {
    let _drive = netcfg::tests::Drive::new("ipif32");
    netcfg::set_test_cards(Some(vec![qemu()]));
    let (ctx, mut m) = x86();
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetIpInterfaceTable", &[0, 0x100]), NO_ERROR);
    let table = m.read_u32(0x100).unwrap();
    assert_eq!(m.read_u32(table), Some(2));
    assert_eq!(m.read_u32(table + 8 + 168 + 152), Some(1500));
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "FreeMibTable", &[table]), NO_ERROR);
    let _ = m.write_u32(0x200, 2);
    let _ = m.write_u32(0x210, 2);
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetIpInterfaceEntry", &[0x200]), NO_ERROR);
    assert_eq!(m.read_u32(0x200 + 152), Some(1500));
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "InitializeIpInterfaceEntry", &[0x200]), 0);
    assert_eq!(call32(&ctx, &mut m, "IPHLPAPI.dll", "GetUnicastIpAddressTable", &[2, 0x100]), NO_ERROR);
}
