//! WSAStringToAddress, WSAAddressToString and WSAHtonl's kin against
//! Windows' answers (`api1906.c` `s2a-*`, `a2s-*`, round 2 `r2-ord-*`,
//! #1906), call by call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/api1906-windows.txt");
const ROUND2: &str = include_str!("testdata/api1906-r2-windows.txt");

const TEXT: u32 = 0x100;
const OUT: u32 = 0x400;
const LEN: u32 = 0x300;
const ADDR: u32 = 0x600;
const BEEF: u32 = 0xBEEF;

fn measured(text: &'static str, prefix: &str) -> &'static str {
    let prefix = format!("{prefix} ");
    text.lines().find(|l| l.starts_with(&prefix)).unwrap_or_else(|| panic!("{prefix}measured"))
}

fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!(" {key}=")).unwrap_or_else(|| panic!("{key} in {line}")) + key.len() + 2;
    line[at..].split(' ').next().unwrap()
}

fn wsa_error(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    crate::win32::winsock::dispatch(ctx, memory, &ImportName::ByName("WSAGetLastError".into()), &[]).unwrap().value
}

/// A call as the program makes it, its thread's last error kept.
fn called(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::winsock::dispatch(ctx, memory, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name}")).value
}

fn signed(value: u32) -> String {
    (value as i32).to_string()
}

/// WSAStringToAddressW/A of `text` the way the probe called it: the
/// answer, the last error, the length and the bytes it showed.
fn string_to_address_line(wide: bool, text: &str, family: u32, room: u32) -> (String, String, String, String) {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(8);
    if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        crate::win32::unicode::write_wide(&mut memory, TEXT, &units, true);
    } else {
        let _ = memory.write_bytes(TEXT, &[text.as_bytes(), &[0]].concat());
    }
    let _ = memory.write_bytes(OUT, &[0xCC; 64]);
    let _ = memory.write_u32(LEN, room);
    called(&ctx, &mut memory, "WSASetLastError", &[BEEF]);
    let name = if wide { "WSAStringToAddressW" } else { "WSAStringToAddressA" };
    let value = called(&ctx, &mut memory, name, &[TEXT, family, 0, OUT, LEN]);
    let shown = if room > 0 && room < 40 { room } else { 40 };
    let bytes: String = memory.read_bytes(OUT, shown as usize).unwrap().iter().map(|b| format!("{b:02x}")).collect();
    (signed(value), wsa_error(&ctx, &mut memory).to_string(), memory.read_u32(LEN).unwrap().to_string(), bytes)
}

#[test]
fn text_becomes_an_address_as_on_windows() {
    let cases: [(&str, &str, u32, u32); 31] = [
        ("v4", "1.2.3.4", AF_INET, 16),
        ("v4-port", "1.2.3.4:80", AF_INET, 16),
        ("v4-port0", "1.2.3.4:0", AF_INET, 16),
        ("v4-port-big", "1.2.3.4:70000", AF_INET, 16),
        ("v4-port-empty", "1.2.3.4:", AF_INET, 16),
        ("v4-short", "1.2.3", AF_INET, 16),
        ("v4-one", "16909060", AF_INET, 16),
        ("v4-hex", "0x7f.0.0.1", AF_INET, 16),
        ("v4-octal", "010.0.0.1", AF_INET, 16),
        ("v4-space", " 1.2.3.4", AF_INET, 16),
        ("v4-trail", "1.2.3.4 ", AF_INET, 16),
        ("v4-name", "localhost", AF_INET, 16),
        ("v4-empty", "", AF_INET, 16),
        ("v4-room8", "1.2.3.4", AF_INET, 8),
        ("v4-room15", "1.2.3.4", AF_INET, 15),
        ("v4-room28", "1.2.3.4", AF_INET, 28),
        ("v6", "::1", AF_INET6, 28),
        ("v6-full", "2001:db8::8:800:200c:417a", AF_INET6, 28),
        ("v6-port", "[::1]:443", AF_INET6, 28),
        ("v6-brackets", "[::1]", AF_INET6, 28),
        ("v6-scope", "fe80::1%5", AF_INET6, 28),
        ("v6-scope-port", "[fe80::1%5]:80", AF_INET6, 28),
        ("v6-mapped", "::ffff:1.2.3.4", AF_INET6, 28),
        ("v6-room16", "::1", AF_INET6, 16),
        ("v6-room27", "::1", AF_INET6, 27),
        ("v6-as-v4", "::1", AF_INET, 16),
        ("unspec-v4", "1.2.3.4", 0, 28),
        ("unspec-v6", "::1", 0, 28),
        ("family17", "1.2.3.4", 17, 28),
        // Text that is no address of the family: Windows' parser leaves
        // bits of what it read in the cleared SOCKADDR; OTW clears it.
        ("v4-as-v6", "1.2.3.4", AF_INET6, 28),
        ("v6-bad", "1:2:3", AF_INET6, 28),
    ];
    for (label, text, family, room) in cases {
        let line = measured(WINDOWS, &format!("s2a-{label}"));
        let (ret, wsa, len, bytes) = string_to_address_line(true, text, family, room);
        assert_eq!((ret.as_str(), wsa.as_str(), len.as_str()), (field(line, "ret"), field(line, "wsa"), field(line, "len")), "{line}");
        if label == "v4-as-v6" || label == "v6-bad" {
            assert_eq!(&bytes[..4], &field(line, "bytes")[..4], "{line}: the family cleared");
            assert_eq!(bytes, "0".repeat(56));
        } else {
            assert_eq!(bytes, field(line, "bytes"), "{line}");
        }
    }
    for (label, text, family, room) in [("v4-port", "1.2.3.4:80", AF_INET, 16), ("v6-port", "[::1]:443", AF_INET6, 28), ("bad", "nope", AF_INET, 16)] {
        let line = measured(WINDOWS, &format!("s2a-A-{label}"));
        let (ret, wsa, len, bytes) = string_to_address_line(false, text, family, room);
        assert_eq!((ret.as_str(), wsa.as_str(), len.as_str(), bytes.as_str()), (field(line, "ret"), field(line, "wsa"), field(line, "len"), field(line, "bytes")), "{line}");
    }
    // No SOCKADDR.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(8);
    crate::win32::unicode::write_wide(&mut memory, TEXT, &"1.2.3.4".encode_utf16().collect::<Vec<_>>(), true);
    let _ = memory.write_u32(LEN, 16);
    let line = measured(WINDOWS, "s2a-null-out");
    assert_eq!(signed(called(&ctx, &mut memory, "WSAStringToAddressW", &[TEXT, AF_INET, 0, 0, LEN])), field(line, "ret"));
    assert_eq!(wsa_error(&ctx, &mut memory).to_string(), field(line, "wsa"));
}

/// The probe's SOCKADDRs, as it changed them from call to call.
fn sockaddrs() -> Vec<(&'static str, bool, Vec<u8>, u32, u32)> {
    let mut v4 = vec![0u8; 32];
    v4[0] = 2;
    v4[4..8].copy_from_slice(&[1, 2, 3, 4]);
    let mut calls = vec![("v4", true, v4.clone(), 16, 64)];
    v4[2..4].copy_from_slice(&80u16.to_be_bytes());
    calls.extend([
        ("v4-port", true, v4.clone(), 16, 64),
        ("v4-room10", true, v4.clone(), 16, 10),
        ("v4-room11", true, v4.clone(), 16, 11),
        ("v4-room0", true, v4.clone(), 16, 0),
        ("v4-addrlen8", true, v4.clone(), 8, 64),
        ("v4-addrlen15", true, v4.clone(), 15, 64),
        ("v4-addrlen28", true, v4.clone(), 28, 64),
    ]);
    v4[8..16].fill(0x55);
    calls.extend([
        ("v4-zero-junk", true, v4.clone(), 16, 64),
        ("A-v4-port", false, v4.clone(), 16, 64),
        ("A-v4-room10", false, v4.clone(), 16, 10),
    ]);
    let mut v6 = vec![0u8; 28];
    v6[0] = 23;
    v6[23] = 1;
    calls.push(("v6", true, v6.clone(), 28, 64));
    v6[2..4].copy_from_slice(&443u16.to_be_bytes());
    calls.push(("v6-port", true, v6.clone(), 28, 64));
    v6[2..4].fill(0);
    v6[8..10].copy_from_slice(&[0xFE, 0x80]);
    v6[24] = 5;
    calls.push(("v6-scope", true, v6.clone(), 28, 64));
    v6[2..4].copy_from_slice(&80u16.to_be_bytes());
    calls.push(("v6-scope-port", true, v6.clone(), 28, 64));
    v6[4..8].copy_from_slice(&7u32.to_be_bytes());
    calls.extend([
        ("v6-flow", true, v6.clone(), 28, 64),
        ("v6-addrlen24", true, v6.clone(), 24, 64),
        ("v6-addrlen16", true, v6.clone(), 16, 64),
        ("v6-room5", true, v6.clone(), 28, 5),
        ("A-v6-scope-port", false, v6.clone(), 28, 64),
    ]);
    let mut mapped = vec![0u8; 28];
    mapped[0] = 23;
    mapped[18..20].fill(0xFF);
    mapped[20] = 1;
    mapped[23] = 4;
    calls.push(("v6-mapped", true, mapped, 28, 64));
    v4[0] = 17;
    calls.push(("family17", true, v4, 16, 64));
    calls
}

#[test]
fn addresses_become_text_as_on_windows() {
    for (label, wide, address, length, room) in sockaddrs() {
        let line = measured(WINDOWS, &format!("a2s-{label}"));
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(8);
        let _ = memory.write_bytes(ADDR, &address);
        let _ = memory.write_bytes(OUT, &[b'#'; 256]);
        let _ = memory.write_u32(LEN, room);
        called(&ctx, &mut memory, "WSASetLastError", &[BEEF]);
        let name = if wide { "WSAAddressToStringW" } else { "WSAAddressToStringA" };
        let value = called(&ctx, &mut memory, name, &[ADDR, length, 0, OUT, LEN]);
        assert_eq!(signed(value), field(line, "ret"), "{line}");
        assert_eq!(wsa_error(&ctx, &mut memory).to_string(), field(line, "wsa"), "{line}");
        assert_eq!(memory.read_u32(LEN).unwrap().to_string(), field(line, "len"), "{line}");
        let text = line.split_once(" text=").unwrap().1;
        if value == 0 {
            let got = if wide {
                String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut memory, OUT))
            } else {
                String::from_utf8_lossy(&crate::win32::read_cstr(&mut memory, OUT)).into_owned()
            };
            assert_eq!(got, text, "{line}");
        } else {
            assert!(text.starts_with("(first ") && text.contains("23)"), "{line}");
            assert_eq!(memory.read_bytes(OUT, 1), Some(vec![b'#']), "{line}: the buffer left alone");
        }
    }
    // No SOCKADDR; no buffer (the length left alone).
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(8);
    let _ = memory.write_u32(LEN, 64);
    for (label, args) in [("a2s-null-addr", [0, 16, 0, OUT, LEN]), ("a2s-null-buf", [ADDR, 16, 0, 0, LEN])] {
        let _ = memory.write_bytes(ADDR, &[2, 0, 0, 80, 1, 2, 3, 4]);
        let line = measured(WINDOWS, label);
        assert_eq!(signed(called(&ctx, &mut memory, "WSAAddressToStringW", &args)), field(line, "ret"));
        assert_eq!(wsa_error(&ctx, &mut memory).to_string(), field(line, "wsa"), "{line}");
        assert_eq!(memory.read_u32(LEN).unwrap().to_string(), field(line, "len"), "{line}");
    }
}

#[test]
fn byte_order_calls_take_sockets_only() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(8);
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::winsock::dispatch(&ctx, memory, &ImportName::ByName(name.into()), args).unwrap().value;
    assert_eq!(call(&mut memory, "WSAStartup", &[0x0202, 0x800]), 0);
    let tcp = call(&mut memory, "socket", &[2, 1, 0]);
    let udp = call(&mut memory, "socket", &[2, 2, 0]);
    let closed = call(&mut memory, "socket", &[2, 2, 0]);
    assert_eq!(call(&mut memory, "closesocket", &[closed]), 0);
    for (label, socket, out) in [("tcp", tcp, true), ("udp", udp, true), ("tcp-null", tcp, false), ("invalid", u32::MAX, true), ("zero", 0, true), ("invalid-null", u32::MAX, false), ("closed", closed, true)] {
        for (function, name, wide) in [("htonl", "WSAHtonl", true), ("ntohl", "WSANtohl", true), ("htons", "WSAHtons", false), ("ntohs", "WSANtohs", false)] {
            let line = measured(ROUND2, &format!("r2-ord-{label} {function}"));
            let _ = memory.write_u32(OUT, 0xCCCC_CCCC);
            call(&mut memory, "WSASetLastError", &[BEEF]);
            let value = if wide { 0x1122_3344 } else { 0x1122 };
            let ret = call(&mut memory, name, &[socket, value, if out { OUT } else { 0 }]);
            assert_eq!(signed(ret), field(line, "ret"), "{line}");
            assert_eq!(wsa_error(&ctx, &mut memory).to_string(), field(line, "wsa"), "{line}");
            let shown = memory.read_u32(OUT).unwrap();
            let shown = if wide { format!("{shown:08x}") } else { format!("{:04x}", shown & 0xFFFF) };
            assert_eq!(shown, field(line, "value"), "{line}");
        }
    }
}
