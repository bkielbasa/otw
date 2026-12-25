//! WinHTTP's proxy configuration calls of a 64-bit program whose
//! structures, strings and outs are above 4 GiB (#2028): the user's and
//! the machine's proxies, WPAD's URL and a proxy auto-config script's
//! answer read and written at their whole addresses, and nothing written
//! in the low 64 KiB. The script is served by the test's own loopback
//! server; WPAD's URL comes from a test DHCP lease.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{serve_script, SCRIPT};
use super::*;
use crate::win32::nt6::testing::High;

const H: u64 = 0x8_0000_0000;

fn api(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    match call(ctx, m, name, args) {
        Some(value) => value,
        None => super::super::winhttp_requests::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled")),
    }
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &units).unwrap();
    at
}

fn text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn the_proxy_configuration_above_4_gib_is_read_and_written_whole() {
    let _drive = crate::win32::netcfg::tests::Drive::new("winhttp-high");
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    // The user's: fAutoDetect, then three pointers of 8 bytes.
    ProxySettings { enabled: true, server: Some("10.0.2.2:3128".into()), bypass: Some("<local>".into()), autoconfig: None, auto_detect: true }.save_user("HKEY_CURRENT_USER");
    let ie = H;
    m.write_bytes_at(ie, &[0xEE; 32]).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpGetIEProxyConfigForCurrentUser", &[ie]), 1);
    assert_eq!(m.read_u32_at(ie), Some(1));
    assert_eq!(m.read_u64_at(ie + 8), Some(0), "no script");
    let proxy = m.read_u64_at(ie + 16).unwrap();
    assert_eq!(text(&mut m, proxy), "10.0.2.2:3128");
    let bypass = m.read_u64_at(ie + 24).unwrap();
    assert_eq!(text(&mut m, bypass), "<local>");
    // The machine's, set and read back with WINHTTP_PROXY_INFO and its
    // strings above 4 GiB.
    let set = H + 0x100;
    let named = put(&mut m, H + 0x1000, "proxy.lan:8080");
    let except = put(&mut m, H + 0x1100, "*.lan");
    m.write_u32_at(set, NAMED_PROXY).unwrap();
    m.write_u64_at(set + 8, named).unwrap();
    m.write_u64_at(set + 16, except).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpSetDefaultProxyConfiguration", &[set]), 1);
    let got = H + 0x200;
    assert_eq!(api(&ctx, &mut m, "WinHttpGetDefaultProxyConfiguration", &[got]), 1);
    assert_eq!(m.read_u32_at(got), Some(NAMED_PROXY));
    let proxy = m.read_u64_at(got + 8).unwrap();
    assert_eq!(text(&mut m, proxy), "proxy.lan:8080");
    let bypass = m.read_u64_at(got + 16).unwrap();
    assert_eq!(text(&mut m, bypass), "*.lan");
    // WPAD's URL from the lease's option 252, its out above 4 GiB.
    let card = crate::win32::netcfg::CardStatus { wpad: Some("http://10.0.2.2:8080/proxy.pac".into()), ..crate::win32::netcfg::tests::qemu_card() };
    crate::win32::netcfg::set_test_cards(Some(vec![card]));
    let out = H + 0x300;
    m.write_u64_at(out, u64::MAX).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpDetectAutoProxyConfigUrl", &[u64::from(DETECT_DHCP), out]), 1);
    let url = m.read_u64_at(out).unwrap();
    assert_eq!(text(&mut m, url), "http://10.0.2.2:8080/proxy.pac");
    crate::win32::netcfg::set_test_cards(None);
    // The script's answer: the URL, WINHTTP_AUTOPROXY_OPTIONS, the
    // script's name and WINHTTP_PROXY_INFO all above 4 GiB.
    let agent = put(&mut m, H + 0x400, "OTW-High/1.0");
    let session = api(&ctx, &mut m, "WinHttpOpen", &[agent, u64::from(NO_PROXY), 0, 0, 0]);
    assert_ne!(session, 0);
    let script = serve_script(SCRIPT);
    let url = put(&mut m, H + 0x2000, "http://www.example.com/");
    let script = put(&mut m, H + 0x2200, &script);
    let options = H + 0x500;
    m.write_bytes_at(options, &[0; 40]).unwrap();
    m.write_u32_at(options, AUTOPROXY_CONFIG_URL).unwrap();
    m.write_u64_at(options + 8, script).unwrap();
    let info = H + 0x600;
    m.write_bytes_at(info, &[0xEE; 24]).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpGetProxyForUrl", &[session, url, options, info]), 1);
    assert_eq!(m.read_u32_at(info), Some(NAMED_PROXY));
    let proxy = m.read_u64_at(info + 8).unwrap();
    assert_eq!(text(&mut m, proxy), "a.example:8080;b.example:8080");
    assert_eq!(m.read_u64_at(info + 16), Some(0));
    low_half_untouched(&m);
}
