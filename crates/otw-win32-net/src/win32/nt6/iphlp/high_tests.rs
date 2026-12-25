//! IP Helper's calls of a 64-bit program whose buffers, sizes and outs
//! are above 4 GiB (#2028): read and written at their whole addresses,
//! the links inside GetAdaptersInfo's and GetNetworkParams' buffers whole,
//! and nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::platform::netcard::CardStatus;
use crate::win32::nt6::testing::High;

const H: u64 = 0x8_0000_0000;

fn card(last: u8) -> CardStatus {
    CardStatus {
        driver: "virtio-net".into(),
        mac: [0x52, 0x54, 0, 0x12, 0x34, last],
        link: true,
        dhcp: true,
        address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)),
        gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
        dns: vec![Ipv4Addr::new(10, 0, 2, 3), Ipv4Addr::new(1, 1, 1, 1)],
        dhcp_server: Some(Ipv4Addr::new(10, 0, 2, 2)),
        ..CardStatus::default()
    }
}

fn api(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"))
}

fn cstr(m: &mut High, at: u64) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr_at(m, at)).into_owned()
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// GetAdaptersInfo's two cards linked by a Next above 4 GiB, and
/// GetNetworkParams' name servers chained there too; the room asked for
/// in a size above 4 GiB.
#[test]
fn adapter_lists_above_4_gib_link_whole() {
    let _drive = crate::win32::netcfg::tests::Drive::new("iphlp-high");
    netcfg::set_test_cards(Some(vec![card(0x56), card(0x57)]));
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let (size, info) = (H, H + 0x1000);
    m.write_u32_at(size, 0).unwrap();
    assert_eq!(api(&ctx, &mut m, "GetAdaptersInfo", &[0, size]), ERROR_BUFFER_OVERFLOW);
    assert_eq!(m.read_u32_at(size), Some(2 * 704));
    assert_eq!(api(&ctx, &mut m, "GetAdaptersInfo", &[info, size]), NO_ERROR);
    // IP_ADAPTER_INFO (64-bit, 704 bytes): Next, then the first address
    // at 440 (its text after the IP_ADDR_STRING's Next).
    assert_eq!(m.read_u64_at(info), Some(info + 704), "the second card, whole");
    assert_eq!(m.read_u64_at(info + 704), Some(0));
    assert_eq!(cstr(&mut m, info + 704 + 440 + 8), "10.0.2.15");
    // FIXED_INFO (600 bytes): CurrentDnsServer... DnsServerList's Next
    // at 272 to the second server after the structure.
    let params = H + 0x2000;
    m.write_u32_at(size, 0x1000).unwrap();
    assert_eq!(api(&ctx, &mut m, "GetNetworkParams", &[params, size]), NO_ERROR);
    assert_eq!(m.read_u64_at(params + 264), Some(params + 272));
    assert_eq!(m.read_u64_at(params + 272), Some(params + 600));
    assert_eq!(cstr(&mut m, params + 600 + 8), "1.1.1.1");
    netcfg::set_test_cards(None);
    low_half_untouched(&m);
}

/// The interface identifiers' conversions, the row by LUID, the count,
/// the address table, a name both ways and the best interface, each with
/// its in and out above 4 GiB.
#[test]
fn interface_calls_above_4_gib_are_whole() {
    let _drive = crate::win32::netcfg::tests::Drive::new("iphlp-high2");
    netcfg::set_test_cards(Some(vec![card(0x56)]));
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let (luid, index, guid, back) = (H, H + 0x10, H + 0x20, H + 0x40);
    assert_eq!(api(&ctx, &mut m, "ConvertInterfaceIndexToLuid", &[2, luid]), NO_ERROR);
    assert_ne!(m.read_u64_at(luid), Some(0));
    assert_eq!(api(&ctx, &mut m, "ConvertInterfaceLuidToIndex", &[luid, index]), NO_ERROR);
    assert_eq!(m.read_u32_at(index), Some(2));
    assert_eq!(api(&ctx, &mut m, "ConvertInterfaceLuidToGuid", &[luid, guid]), NO_ERROR);
    assert_eq!(api(&ctx, &mut m, "ConvertInterfaceGuidToLuid", &[guid, back]), NO_ERROR);
    assert_eq!(m.read_u64_at(back), m.read_u64_at(luid));
    let name = H + 0x100;
    assert_eq!(api(&ctx, &mut m, "ConvertInterfaceLuidToNameW", &[luid, name, 64]), NO_ERROR);
    assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut m, name)), "ethernet_32768");
    assert_eq!(api(&ctx, &mut m, "ConvertInterfaceNameToLuidW", &[name, back + 8]), NO_ERROR);
    assert_eq!(m.read_u64_at(back + 8), m.read_u64_at(luid));
    // if_indextoname's buffer given back whole, if_nametoindex's name.
    let ansi = H + 0x200;
    assert_eq!(api(&ctx, &mut m, "if_indextoname", &[2, ansi]), ansi);
    assert_eq!(cstr(&mut m, ansi), "ethernet_32768");
    assert_eq!(api(&ctx, &mut m, "if_nametoindex", &[ansi]), 2);
    // GetIfEntry2's row by its LUID.
    let row = H + 0x1000;
    m.write_bytes_at(row, &[0; IF_ROW2]).unwrap();
    let value = m.read_u64_at(luid).unwrap();
    m.write_u64_at(row, value).unwrap();
    assert_eq!(api(&ctx, &mut m, "GetIfEntry2", &[row]), NO_ERROR);
    assert_eq!(m.read_u32_at(row + 8), Some(2));
    let count = H + 0x300;
    assert_eq!(api(&ctx, &mut m, "GetNumberOfInterfaces", &[count]), NO_ERROR);
    assert!(m.read_u32_at(count).is_some_and(|n| n >= 1));
    // GetIpAddrTable: the room asked, then the address.
    let (table, room) = (H + 0x2000, H + 0x310);
    m.write_u32_at(room, 0).unwrap();
    assert_eq!(api(&ctx, &mut m, "GetIpAddrTable", &[table, room, 0]), ERROR_INSUFFICIENT_BUFFER);
    assert_eq!(api(&ctx, &mut m, "GetIpAddrTable", &[table, room, 0]), NO_ERROR);
    assert_eq!(m.read_bytes_at(table + 4, 4), Some(vec![10, 0, 2, 15]));
    // GetBestInterfaceEx's sockaddr_in and its index out.
    let (address, best) = (H + 0x400, H + 0x420);
    m.write_bytes_at(address, &[2, 0, 0, 0, 8, 8, 8, 8]).unwrap();
    assert_eq!(api(&ctx, &mut m, "GetBestInterfaceEx", &[address, best]), NO_ERROR);
    assert_eq!(m.read_u32_at(best), Some(2));
    netcfg::set_test_cards(None);
    low_half_untouched(&m);
}

/// FreeMibTable of a pointer above 4 GiB whose low half is one of OTW's
/// tables (Round 19 of #2028): it is none of them, and that table stays;
/// the table itself is freed.
#[test]
fn free_mib_table_above_4_gib_frees_none_of_otws_tables() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let table = ctx.shared.borrow().heap.alloc(64).unwrap();
    assert_eq!(api(&ctx, &mut m, "FreeMibTable", &[(1 << 32) | u64::from(table)]), NO_ERROR);
    assert!(ctx.shared.borrow().heap.size_of(table).is_some(), "OTW's table is still there");
    assert_eq!(api(&ctx, &mut m, "FreeMibTable", &[u64::from(table)]), NO_ERROR);
    assert!(ctx.shared.borrow().heap.size_of(table).is_none(), "freed");
    low_half_untouched(&m);
}
