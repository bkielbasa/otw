//! IP Helper's interface, unicast address, route and neighbour calls of a
//! 64-bit program whose rows, addresses and outs are above 4 GiB (#2028):
//! GetIpInterfaceTable, GetUnicastIpAddressTable, GetIpInterfaceEntry,
//! InitializeIpInterfaceEntry, GetIpForwardTable2, GetIpNetTable2,
//! GetBestRoute2, GetIpNetEntry2 and ResolveIpNetEntry2, through the real
//! dispatch. Each answers as the same call with everything at a low
//! address does (the tables' pointers 8 bytes, whole), and nothing is
//! written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

use super::super::route::{FORWARD_ROW, NET_ROW, SOCKADDR_INET};
use super::*;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::platform::netcard::CardStatus;
use crate::win32::netcfg;
use crate::win32::nt6::testing::High;

const H: u64 = 0x8_0000_0000;
/// Where the reference run has the same structures.
const LOW: u64 = 0x2_0000;

fn card() -> CardStatus {
    CardStatus {
        driver: "virtio-net".into(),
        mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56],
        link: true,
        dhcp: true,
        address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)),
        gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
        ..CardStatus::default()
    }
}

fn iphlp(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = crate::win32::x64::call(ctx, m, "iphlpapi.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn sockaddr(address: Ipv4Addr) -> Vec<u8> {
    let mut bytes = vec![0u8; SOCKADDR_INET];
    bytes[..2].copy_from_slice(&2u16.to_le_bytes());
    bytes[4..8].copy_from_slice(&address.octets());
    bytes
}

/// The table an out at `out` points at (count, then `row` bytes each).
fn table_at(m: &mut High, out: u64, row: usize) -> Vec<u8> {
    let table = m.read_u64_at(out).unwrap();
    let count = m.read_u32_at(table).unwrap() as usize;
    m.read_bytes_at(table, TABLE_ROWS + count * row).unwrap()
}

/// Every call with its structures from `base`: (what, status, bytes).
fn scenario(base: u64) -> (Vec<(&'static str, u64, Vec<u8>)>, High) {
    let (ctx, mut m) = (ApiContext::default(), High::new());
    ctx.shared.borrow_mut().x64 = true;
    let mut seen = Vec::new();
    // The tables, their pointers written whole.
    for (name, row) in [("GetIpInterfaceTable", IP_INTERFACE_ROW), ("GetUnicastIpAddressTable", UNICAST_ROW), ("GetIpForwardTable2", FORWARD_ROW), ("GetIpNetTable2", NET_ROW)] {
        let out = base + 0x10;
        m.write_u64_at(out, 0xEEEE_EEEE_EEEE_EEEE).unwrap();
        let status = iphlp(&ctx, &mut m, name, &[0, out]);
        seen.push((name, status, table_at(&mut m, out, row)));
    }
    // GetIpNetTable2 of a family there is none of: the pointer NULL.
    m.write_u64_at(base + 0x10, 0xEEEE_EEEE_EEEE_EEEE).unwrap();
    let status = iphlp(&ctx, &mut m, "GetIpNetTable2", &[7, base + 0x10]);
    seen.push(("GetIpNetTable2 bad family", status, m.read_bytes_at(base + 0x10, 8).unwrap()));
    // An interface row by its index, and one initialized.
    let row = base + 0x100;
    m.write_bytes_at(row, &vec![0xAA; IP_INTERFACE_ROW]).unwrap();
    m.write_bytes_at(row, &2u16.to_le_bytes()).unwrap();
    m.write_bytes_at(row + 8, &[0; 8]).unwrap();
    m.write_u32_at(row + 16, 1).unwrap();
    let status = iphlp(&ctx, &mut m, "GetIpInterfaceEntry", &[row]);
    seen.push(("GetIpInterfaceEntry", status, m.read_bytes_at(row, IP_INTERFACE_ROW).unwrap()));
    let status = iphlp(&ctx, &mut m, "InitializeIpInterfaceEntry", &[row]);
    seen.push(("InitializeIpInterfaceEntry", status, m.read_bytes_at(row, IP_INTERFACE_ROW).unwrap()));
    // The best route to the gateway: the row and the source.
    let (destination, route, source) = (base + 0x300, base + 0x400, base + 0x500);
    m.write_bytes_at(destination, &sockaddr(Ipv4Addr::new(10, 0, 2, 2))).unwrap();
    m.write_bytes_at(route, &vec![0xAA; FORWARD_ROW]).unwrap();
    m.write_bytes_at(source, &vec![0xAA; SOCKADDR_INET]).unwrap();
    let status = iphlp(&ctx, &mut m, "GetBestRoute2", &[0, 0, 0, destination, 0, route, source]);
    let mut bytes = m.read_bytes_at(route, FORWARD_ROW).unwrap();
    bytes.extend(m.read_bytes_at(source, SOCKADDR_INET).unwrap());
    seen.push(("GetBestRoute2", status, bytes));
    // The card's own address as a neighbour, by no interface: found by
    // its route.
    for name in ["ResolveIpNetEntry2", "GetIpNetEntry2"] {
        let neighbour = base + 0x600;
        let mut row = vec![0u8; NET_ROW];
        row[..SOCKADDR_INET].copy_from_slice(&sockaddr(Ipv4Addr::new(10, 0, 2, 15)));
        m.write_bytes_at(neighbour, &row).unwrap();
        let status = iphlp(&ctx, &mut m, name, &[neighbour, 0]);
        seen.push((name, status, m.read_bytes_at(neighbour, NET_ROW).unwrap()));
    }
    (seen, m)
}

#[test]
fn rows_addresses_and_outs_above_4_gib_answer_as_low_ones() {
    let _drive = netcfg::tests::Drive::new("ipif-high");
    netcfg::set_test_cards(Some(vec![card()]));
    let (low, _) = scenario(LOW);
    let (high, m) = scenario(H);
    for (expected, got) in low.iter().zip(&high) {
        assert_eq!(expected, got, "{}", expected.0);
    }
    assert_eq!(low.len(), high.len());
    // What there is to compare: rows found, the route, the neighbour.
    let status = |name: &str| low.iter().find(|s| s.0 == name).unwrap().1;
    for name in ["GetIpInterfaceTable", "GetIpForwardTable2", "GetIpInterfaceEntry", "GetBestRoute2", "ResolveIpNetEntry2"] {
        assert_eq!(status(name), NO_ERROR, "{name}");
    }
    assert!(u32::from_le_bytes(low[0].2[..4].try_into().unwrap()) >= 2, "the loopback and the card");
    assert_eq!(status("GetIpNetTable2 bad family"), ERROR_INVALID_PARAMETER);
    assert_eq!(low.iter().find(|s| s.0 == "GetIpNetTable2 bad family").unwrap().2, vec![0; 8], "the pointer NULL, 8 bytes");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
