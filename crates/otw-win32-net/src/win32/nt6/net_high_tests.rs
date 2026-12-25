//! IPHLPAPI's adapters and notifications and DNSAPI's queries of a 64-bit
//! program whose buffers and outs are above 4 GiB (#2028): written at
//! their whole addresses (GetAdaptersAddresses' entries with their
//! pointers into the buffer whole), and nothing in the low 64 KiB. No
//! name server is asked: the query is of a type OTW does not ask for.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const H: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn api(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// DnsFree (flat and record list) and DnsRecordListFree of a pointer
/// above 4 GiB whose low half is one of OTW's blocks (Round 19 of #2028):
/// it is none of OTW's records, and that block stays.
#[test]
fn dns_free_above_4_gib_frees_none_of_otws_blocks() {
    let (ctx, mut m) = x64();
    let block = ctx.shared.borrow().heap.alloc(64).unwrap();
    let alias = (1 << 32) | u64::from(block);
    for (name, kind) in [("DnsFree", 0), ("DnsFree", 1), ("DnsRecordListFree", 1)] {
        assert_eq!(api(&ctx, &mut m, name, &[alias, kind]), 0);
        assert!(ctx.shared.borrow().heap.size_of(block).is_some(), "{name}({kind}): OTW's block is still there");
    }
    assert_eq!(api(&ctx, &mut m, "DnsFree", &[u64::from(block), 0]), 0);
    assert!(ctx.shared.borrow().heap.size_of(block).is_none(), "freed");
    low_half_untouched(&m);
}

#[test]
fn a_64_bit_programs_adapters_hint_handles_and_records_above_4_gib_are_whole() {
    let card = CardStatus {
        driver: "virtio-net".into(),
        mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56],
        link: true,
        address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)),
        gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
        ..CardStatus::default()
    };
    netcfg::set_test_cards(Some(vec![card]));
    let (ctx, mut m) = x64();
    // The hint: NL_NETWORK_CONNECTIVITY_HINT, written whole.
    let hint = status::now().hint().bytes();
    m.write_bytes_at(H, &vec![0xAA; hint.len()]).unwrap();
    assert_eq!(api(&ctx, &mut m, "GetNetworkConnectivityHint", &[H]), NO_ERROR);
    assert_eq!(m.read_bytes_at(H, hint.len()).unwrap(), hint.to_vec());
    // Registrations: each &handle 8 bytes, whole.
    for (i, name) in ["NotifyIpInterfaceChange", "NotifyUnicastIpAddressChange", "NotifyRouteChange2"].into_iter().enumerate() {
        let out = H + 0x100 + 8 * i as u64;
        m.write_u64_at(out, u64::MAX).unwrap();
        assert_eq!(api(&ctx, &mut m, name, &[u64::from(AF_UNSPEC), 0x40_1000, H + 0x55, 0, out]), NO_ERROR, "{name}");
        let handle = m.read_u64_at(out).unwrap();
        assert!(handle != 0 && handle < 1 << 32, "{name}: {handle:#x}");
        assert_eq!(api(&ctx, &mut m, "CancelMibChangeNotify2", &[handle]), NO_ERROR);
    }
    m.write_u64_at(H + 0x200, u64::MAX).unwrap();
    assert_eq!(api(&ctx, &mut m, "NotifyNetworkConnectivityHintChange", &[0x40_1000, H + 0x55, 0, H + 0x200]), NO_ERROR);
    let handle = m.read_u64_at(H + 0x200).unwrap();
    assert!(handle != 0 && handle < 1 << 32, "{handle:#x}");
    // GetAdaptersAddresses: the room asked, then the entries at the
    // buffer, their pointers (the next entry, the strings, the unicast
    // address and its SOCKADDR) whole, into it.
    let (buffer, size) = (H + 0x1000, H + 0x300);
    m.write_u32_at(size, 16).unwrap();
    assert_eq!(api(&ctx, &mut m, "GetAdaptersAddresses", &[0, 0, 0, buffer, size]), ERROR_BUFFER_OVERFLOW);
    let needed = m.read_u32_at(size).unwrap();
    assert!(needed >= 2 * 448, "two adapters: {needed}");
    assert_eq!(api(&ctx, &mut m, "GetAdaptersAddresses", &[0, 0, 0, buffer, size]), NO_ERROR);
    let within = |at: u64| at > buffer && at < buffer + u64::from(needed);
    let next = m.read_u64_at(buffer + 8).unwrap();
    assert!(within(next), "the second entry: {next:#x}");
    let friendly = m.read_u64_at(buffer + 72).unwrap();
    assert!(within(friendly), "{friendly:#x}");
    assert!(!crate::win32::unicode::read_wstr_at(&mut m, friendly).is_empty());
    let unicast = m.read_u64_at(buffer + 24).unwrap();
    assert!(within(unicast), "{unicast:#x}");
    let socket = m.read_u64_at(unicast + 16).unwrap();
    assert_eq!(m.read_bytes_at(socket + 4, 4).unwrap(), [10, 0, 2, 15]);
    // DnsQuery: the name read whole, &results cleared whole (an AAAA
    // query is not asked: not implemented).
    let name: Vec<u8> = "example.test".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(H + 0x400, &name).unwrap();
    m.write_bytes_at(H + 0x480, b"example.test\0").unwrap();
    for (function, at) in [("DnsQuery_W", H + 0x400), ("DnsQuery_A", H + 0x480), ("DnsQuery_UTF8", H + 0x480)] {
        m.write_u64_at(H + 0x500, u64::MAX).unwrap();
        assert_eq!(api(&ctx, &mut m, function, &[at, 28, 0, 0, H + 0x500, 0]), DNS_ERROR_RCODE_NOT_IMPLEMENTED, "{function}");
        assert_eq!(m.read_u64_at(H + 0x500), Some(0), "{function}");
    }
    netcfg::set_test_cards(None);
    low_half_untouched(&m);
}
