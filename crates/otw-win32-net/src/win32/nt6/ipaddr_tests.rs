#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{call, guest_string, x64, x86, call32, Sparse};
use super::*;
use crate::win32::ApiContext;

/// What Windows printed (`iphlp1614.c`, #1614).
const WINDOWS: &str = include_str!("testdata/iphlp1614-windows.txt");

const STRING: u32 = 0x3000;
const BUFFER: u32 = 0x2000;
const ADDRESS: u32 = 0x1000;
const TERM: u32 = 0x4000;
const OUT: u32 = 0x4100;
const PORT: u32 = 0x4200;
const SCOPE: u32 = 0x4300;
const LEN: u32 = 0x4400;

/// A line's `key=value` fields (a quoted value whole).
fn fields(line: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].rsplit(' ').next().unwrap().to_string();
        let after = &rest[eq + 1..];
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            let end = quoted.find('"').unwrap();
            (quoted[..end].to_string(), &quoted[end + 1..])
        } else {
            let end = after.find(' ').unwrap_or(after.len());
            (after[..end].to_string(), &after[end..])
        };
        out.push((key, value));
        rest = next;
    }
    out
}

fn get<'a>(f: &'a [(String, String)], key: &str) -> &'a str {
    &f.iter().find(|(k, _)| k == key).unwrap_or_else(|| panic!("{key}")).1
}

fn num(value: &str) -> u64 {
    value.strip_prefix("0x").map_or_else(|| value.parse().unwrap(), |hex| u64::from_str_radix(hex, 16).unwrap())
}

fn hex_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
}

/// The quoted string a parse line is about.
fn quoted(line: &str) -> &str {
    let start = line.find('"').unwrap() + 1;
    &line[start..start + line[start..].find('"').unwrap()]
}

/// The text at the buffer up to its zero, where that zero is, and the
/// unit after it.
fn text_at(m: &mut Sparse, wide: bool, room: usize) -> (String, i64, u64) {
    let unit = if wide { 2 } else { 1 };
    let bytes = m.read_bytes(BUFFER, room * unit).unwrap();
    let units: Vec<u16> = if wide { bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect() } else { bytes.iter().map(|&b| u16::from(b)).collect() };
    let nul = units.iter().position(|&u| u == 0);
    let text: String = units[..nul.unwrap_or(room)].iter().map(|&u| char::from_u32(u32::from(u)).unwrap()).collect();
    let after = nul.and_then(|n| units.get(n + 1)).map_or(0, |&u| u64::from(u));
    (text, nul.map_or(-1, |n| n as i64), after)
}

fn fill_z(m: &mut Sparse, wide: bool, room: usize) {
    let unit: &[u8] = if wide { &[0x5A, 0] } else { &[0x5A] };
    let _ = m.write_bytes(BUFFER, &unit.repeat(room));
}

/// Every address Windows wrote as text is written the same, with the
/// same lengths and answers, A and W alike (#1614).
#[test]
fn addresses_are_written_as_windows_writes_them() {
    let (ctx, mut m): (ApiContext, Sparse) = x64();
    let mut checked = 0;
    for line in WINDOWS.lines().filter(|l| l.starts_with("v4tos") || l.starts_with("v6tos")) {
        let words: Vec<&str> = line.split(' ').collect();
        let v6 = words[0].starts_with("v6");
        let f = fields(line);
        if words[1].starts_with("null") {
            continue; // (addresses_are_refused_without_their_pointers)
        }
        let address = hex_bytes(words[1]);
        let _ = m.write_bytes(ADDRESS, &address);
        let size = words[2] == "size";
        for wide in [false, true] {
            let suffix = if wide { "W" } else { "A" };
            let room = if v6 { 80 } else { 64 };
            let ex = words[0].ends_with("ex");
            let name = format!("RtlIpv{}AddressToString{}{suffix}", if v6 { 6 } else { 4 }, if ex { "Ex" } else { "" });
            fill_z(&mut m, wide, room);
            if !ex {
                let end = call(&ctx, &mut m, &name, &[u64::from(ADDRESS), u64::from(BUFFER)]);
                let (text, nul, after) = text_at(&mut m, wide, room);
                let unit = if wide { 2 } else { 1 };
                assert_eq!(((end - u64::from(BUFFER)) / unit).to_string(), get(&f, "ret_off"), "{line} {suffix}");
                assert_eq!(text, get(&f, "text"), "{line} {suffix}");
                assert_eq!(nul.to_string(), get(&f, "nul_at"), "{line}");
                assert_eq!(after, 0x5A, "{line}: nothing written after the zero");
                checked += 1;
                continue;
            }
            let (port, scope) = if size {
                (if v6 { 443 } else { 80 }, 5)
            } else {
                (num(get(&f, "port")) as u16, if v6 { num(get(&f, "scope")) as u32 } else { 0 })
            };
            let _ = m.write_u32(LEN, if size { num(get(&f, "room")) as u32 } else { room as u32 });
            let network = u64::from(port.swap_bytes());
            let args: Vec<u64> = if v6 {
                vec![u64::from(ADDRESS), u64::from(scope), network, u64::from(BUFFER), u64::from(LEN)]
            } else {
                vec![u64::from(ADDRESS), network, u64::from(BUFFER), u64::from(LEN)]
            };
            let status = call(&ctx, &mut m, &name, &args);
            assert_eq!(status, num(get(&f, "ret")), "{line} {suffix}");
            assert_eq!(u64::from(m.read_u32(LEN).unwrap()), num(get(&f, "len")), "{line} {suffix}");
            if size {
                let first = m.read_bytes(BUFFER, 1).unwrap()[0];
                assert_eq!(u64::from(first), u64::from_str_radix(get(&f, "first"), 16).unwrap() & 0xFF, "{line} {suffix}");
            } else {
                let (text, nul, after) = text_at(&mut m, wide, room);
                assert_eq!(text, get(&f, "text"), "{line} {suffix}");
                assert_eq!(nul.to_string(), get(&f, "nul_at"), "{line}");
                assert_eq!(after, 0x5A, "{line}");
            }
            checked += 1;
        }
    }
    assert!(checked > 900, "{checked} lines replayed");
}

/// A NULL address or length is STATUS_INVALID_PARAMETER, the length
/// left; a NULL buffer too, its length said when too small (#1614).
#[test]
fn addresses_are_refused_without_their_pointers() {
    let (ctx, mut m): (ApiContext, Sparse) = x64();
    let _ = m.write_bytes(ADDRESS, &[1, 2, 3, 4]);
    for line in WINDOWS.lines().filter(|l| l.starts_with("v4tosex null") || l.starts_with("v6tosex null")) {
        let words: Vec<&str> = line.split(' ').collect();
        let f = fields(line);
        let v6 = words[0].starts_with("v6");
        let room = if v6 { 80 } else { 64 };
        let (address, buffer, len, start) = match words[1] {
            "null_addr" => (0, BUFFER, LEN, room),
            "null_buf" => (ADDRESS, 0, LEN, room),
            "null_len" => (ADDRESS, BUFFER, 0, room),
            "null_buf_len0" => (ADDRESS, 0, LEN, 0),
            other => panic!("{other}"),
        };
        let _ = m.write_u32(LEN, start);
        let args: Vec<u64> = if v6 { vec![address, 0, 0, buffer, len] } else { vec![address, 0, buffer, len] }.into_iter().map(u64::from).collect();
        let name = if v6 { "RtlIpv6AddressToStringExA" } else { "RtlIpv4AddressToStringExA" };
        assert_eq!(call(&ctx, &mut m, name, &args), num(get(&f, "ret")), "{line}");
        if len != 0 {
            assert_eq!(u64::from(m.read_u32(LEN).unwrap()), num(get(&f, "len")), "{line}");
        }
    }
}

/// Every string Windows parsed parses the same: its answer, where it
/// stopped, the address, scope id and port, A and W alike. Where a parse
/// fails partway Windows leaves part of an address written; OTW writes
/// none (#1614).
#[test]
fn strings_are_parsed_as_windows_parses_them() {
    let (ctx, mut m): (ApiContext, Sparse) = x64();
    let mut checked = 0;
    for line in WINDOWS.lines().filter(|l| l.starts_with("v4from") || l.starts_with("v6from")) {
        let kind = line.split(' ').next().unwrap();
        let text = quoted(line);
        let f = fields(&line[line.rfind('"').unwrap() + 1..]);
        let v6 = kind.starts_with("v6");
        let ex = kind.ends_with("ex");
        let strict = !v6 && get(&f, "strict") == "1";
        for wide in [false, true] {
            let suffix = if wide { "W" } else { "A" };
            let name = format!("RtlIpv{}StringToAddress{}{suffix}", if v6 { 6 } else { 4 }, if ex { "Ex" } else { "" });
            let _ = m.write_bytes(STRING, &guest_string(&name, text));
            let _ = m.write_u64(TERM, 0);
            let _ = m.write_bytes(OUT, &[0xCC; 16]);
            let _ = m.write_bytes(PORT, &[0xCC; 2]);
            let _ = m.write_bytes(SCOPE, &[0xCC; 4]);
            let s = u64::from(STRING);
            let args: Vec<u64> = match (v6, ex) {
                (false, false) => vec![s, u64::from(strict), u64::from(TERM), u64::from(OUT)],
                (false, true) => vec![s, u64::from(strict), u64::from(OUT), u64::from(PORT)],
                (true, false) => vec![s, u64::from(TERM), u64::from(OUT)],
                (true, true) => vec![s, u64::from(OUT), u64::from(SCOPE), u64::from(PORT)],
            };
            let status = call(&ctx, &mut m, &name, &args);
            let windows_status = num(get(&f, "ret"));
            assert_eq!(status, windows_status, "{line} {suffix}");
            if !ex {
                let term = m.read_u64(TERM).unwrap();
                let want = get(&f, "term");
                let ours = if term == 0 { "-1".to_string() } else { ((term - s) / if wide { 2 } else { 1 }).to_string() };
                assert_eq!(ours, want, "{line} {suffix}: the terminator");
            }
            // The address: as Windows has it where it wrote all of it,
            // else untouched.
            let size = if v6 { 16 } else { 4 };
            let windows = get(&f, "addr");
            let ours = m.read_bytes(OUT, size).unwrap();
            let ours: String = if v6 { ours.iter().map(|b| format!("{b:02x}")).collect() } else { format!("{:08x}", u32::from_be_bytes(ours[..4].try_into().unwrap())) };
            if windows.contains("cc") {
                assert_eq!(ours, "cc".repeat(size), "{line} {suffix}: no address written");
            } else {
                assert_eq!(ours, windows, "{line} {suffix}");
            }
            if ex {
                let port = u16::from_le_bytes(m.read_bytes(PORT, 2).unwrap()[..2].try_into().unwrap());
                assert_eq!(format!("{port:04x}"), get(&f, "port"), "{line} {suffix}: the port");
                if v6 {
                    let scope = m.read_u32(SCOPE).unwrap();
                    assert_eq!(format!("{scope:x}"), get(&f, "scope"), "{line} {suffix}: the scope id");
                }
            }
            checked += 1;
        }
    }
    assert!(checked > 700, "{checked} lines replayed");
}

/// The text forms by themselves: zero runs, the dotted tails, a scope id
/// and a port (#1614).
#[test]
fn the_text_forms() {
    let v6 = |hex: &str| -> [u8; 16] { hex_bytes(hex).try_into().unwrap() };
    assert_eq!(ipv6_text(v6("20010db8000000000001000000000001")), "2001:db8::1:0:0:1", "the first of two equal runs");
    assert_eq!(ipv6_text(v6("00010000000200030004000500060007")), "1:0:2:3:4:5:6:7", "one zero group stays");
    assert_eq!(ipv6_text(v6("00000000000000000000ffff00000001")), "::ffff:0:1", "mapped, its seventh group 0: not dotted");
    assert_eq!(ipv6_text(v6("fe8000000000000000005efe00000001")), "fe80::5efe:0.0.0.1", "ISATAP: dotted whatever its IPv4 part");
    assert_eq!(ipv6_text_ex(v6("fe800000000000000000000000000001"), 5, 443), "[fe80::1%5]:443");
    assert_eq!(ipv4_text_ex([1, 2, 3, 4], 80), "1.2.3.4:80");
    let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    assert_eq!(parse_ipv4(&w("0x7f.1"), false).address, Some([127, 0, 0, 1]));
    assert_eq!(parse_ipv4_ex(&w("1.2.3.4:0"), false).0, false, "an IPv4 port of 0 written \"0\" is refused");
    assert_eq!(parse_ipv6_ex(&w("[::1]:0")).0, true);
    assert_eq!(parse_ipv6_ex(&w("[fe80::1%5]:443")), (true, Some(v6("fe800000000000000000000000000001")), 5, 443));
}

/// A 32-bit program calls them too, with its own pointers (#1614).
#[test]
fn programs_of_32_bits_reach_them() {
    let (ctx, mut m) = x86();
    let _ = m.write_bytes(ADDRESS, &[10, 0, 2, 15]);
    let _ = m.write_u32(LEN, 64);
    assert_eq!(call32(&ctx, &mut m, "ntdll.dll", "RtlIpv4AddressToStringExA", &[ADDRESS, 0x5000, BUFFER, LEN]), STATUS_SUCCESS);
    assert_eq!(m.read_bytes(BUFFER, 13).unwrap(), b"10.0.2.15:80\0");
    assert_eq!(m.read_u32(LEN), Some(13));
    let _ = m.write_bytes(STRING, b"::1\0");
    assert_eq!(call32(&ctx, &mut m, "ntdll.dll", "RtlIpv6StringToAddressA", &[STRING, TERM, OUT]), STATUS_SUCCESS);
    assert_eq!(m.read_u32(TERM), Some(STRING + 3), "a 32-bit pointer");
    assert_eq!(m.read_bytes(OUT + 15, 1).unwrap(), [1]);
}
