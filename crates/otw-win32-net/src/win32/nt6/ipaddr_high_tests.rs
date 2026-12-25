//! NTDLL's IP address text functions of a 64-bit program whose addresses,
//! strings, buffers and outs are above 4 GiB (#2028): read and written at
//! their whole addresses (a terminator pointer back into the string 8
//! bytes, whole), A and W alike, and nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::High;

const H: u64 = 0x8_0000_0000;
const ADDRESS: u64 = H;
const BUFFER: u64 = H + 0x100;
const LEN: u64 = H + 0x200;
const STRING: u64 = H + 0x300;
const TERM: u64 = H + 0x400;
const OUT: u64 = H + 0x500;
const PORT: u64 = H + 0x600;
const SCOPE: u64 = H + 0x700;

fn api(m: &mut High, name: &str, args: &[u64]) -> u64 {
    call(m, name, args).unwrap_or_else(|| panic!("{name} not handled"))
}

/// `text` at `at`, wide or not.
fn put(m: &mut High, at: u64, text: &str, wide: bool) {
    let mut bytes: Vec<u8> = if wide { text.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { text.as_bytes().to_vec() };
    bytes.extend(core::iter::repeat_n(0, if wide { 2 } else { 1 }));
    m.write_bytes_at(at, &bytes).unwrap();
}

fn get(m: &mut High, at: u64, wide: bool) -> String {
    if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr_at(m, at)).into_owned()
    }
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn addresses_and_their_text_above_4_gib_are_read_and_written_whole() {
    let mut m = High::new();
    let v6: [u8; 16] = [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    for (suffix, wide) in [("A", false), ("W", true)] {
        let unit = if wide { 2 } else { 1 };
        let f = |name: &str| format!("{name}{suffix}");
        // To text: the end of what was written, whole.
        m.write_bytes_at(ADDRESS, &[10, 0, 2, 15]).unwrap();
        assert_eq!(api(&mut m, &f("RtlIpv4AddressToString"), &[ADDRESS, BUFFER]), BUFFER + 9 * unit);
        assert_eq!(get(&mut m, BUFFER, wide), "10.0.2.15");
        m.write_bytes_at(ADDRESS + 0x20, &v6).unwrap();
        assert_eq!(api(&mut m, &f("RtlIpv6AddressToString"), &[ADDRESS + 0x20, BUFFER]), BUFFER + 11 * unit);
        assert_eq!(get(&mut m, BUFFER, wide), "2001:db8::1");
        // The Ex forms: port (network order) and scope, the length's room.
        m.write_u32_at(LEN, 64).unwrap();
        assert_eq!(api(&mut m, &f("RtlIpv4AddressToStringEx"), &[ADDRESS, 80u16.swap_bytes().into(), BUFFER, LEN]), 0);
        assert_eq!((get(&mut m, BUFFER, wide), m.read_u32_at(LEN)), ("10.0.2.15:80".into(), Some(13)));
        m.write_u32_at(LEN, 64).unwrap();
        assert_eq!(api(&mut m, &f("RtlIpv6AddressToStringEx"), &[ADDRESS + 0x20, 3, 443u16.swap_bytes().into(), BUFFER, LEN]), 0);
        assert_eq!(get(&mut m, BUFFER, wide), "[2001:db8::1%3]:443");
        // Too little room: the room needed, written whole.
        m.write_u32_at(LEN, 2).unwrap();
        assert_ne!(api(&mut m, &f("RtlIpv4AddressToStringEx"), &[ADDRESS, 0, BUFFER, LEN]), 0);
        assert_eq!(m.read_u32_at(LEN), Some(10));

        // From text: the terminator a pointer into the string, 8 bytes.
        put(&mut m, STRING, "192.168.1.2 rest", wide);
        m.write_u64_at(TERM, u64::MAX).unwrap();
        assert_eq!(api(&mut m, &f("RtlIpv4StringToAddress"), &[STRING, 1, TERM, OUT]), 0);
        assert_eq!(m.read_u64_at(TERM), Some(STRING + 11 * unit));
        assert_eq!(m.read_bytes_at(OUT, 4).unwrap(), [192, 168, 1, 2]);
        put(&mut m, STRING, "2001:db8::1", wide);
        assert_eq!(api(&mut m, &f("RtlIpv6StringToAddress"), &[STRING, TERM, OUT + 0x10]), 0);
        assert_eq!(m.read_u64_at(TERM), Some(STRING + 11 * unit));
        assert_eq!(m.read_bytes_at(OUT + 0x10, 16).unwrap(), v6.to_vec());
        // The Ex forms: the address, scope and port outs.
        put(&mut m, STRING, "10.1.2.3:8080", wide);
        assert_eq!(api(&mut m, &f("RtlIpv4StringToAddressEx"), &[STRING, 1, OUT + 0x30, PORT]), 0);
        assert_eq!(m.read_bytes_at(OUT + 0x30, 4).unwrap(), [10, 1, 2, 3]);
        assert_eq!(m.read_bytes_at(PORT, 2).unwrap(), 8080u16.to_be_bytes());
        put(&mut m, STRING, "[2001:db8::1%7]:443", wide);
        m.write_u32_at(SCOPE, 0xAAAA).unwrap();
        assert_eq!(api(&mut m, &f("RtlIpv6StringToAddressEx"), &[STRING, OUT + 0x40, SCOPE, PORT + 4]), 0);
        assert_eq!(m.read_bytes_at(OUT + 0x40, 16).unwrap(), v6.to_vec());
        assert_eq!((m.read_u32_at(SCOPE), m.read_bytes_at(PORT + 4, 2).unwrap()), (Some(7), 443u16.to_be_bytes().to_vec()));
    }
    low_half_untouched(&m);
}
